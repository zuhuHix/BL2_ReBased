//! Owner: lane W6-SKILLS. Skill trees: the runtime `PlayerSkillTree` built from a `SkillTreeDefinition`, the tier and
//! branch unlock rule, spending and setting grades, the reset, the state readers, and the tree natives
//! (NATIVE_SKILLS.md sections 2 and 3). AI-assisted (Claude Code).
//!
//! **Evidence.** Read from the executable (NATIVE_SKILLS.md, lane G7); every rule is **UNVERIFIED in the running game**
//! except where a line says otherwise. The host rule this replaces (a tier opens when its branch holds the sum of
//! the lower tiers' `PointsToUnlockNextTier`) matched 55 traced spends on 2026-09-27 (PHASELOCK_STOCK_DATA.md), which
//! this rule agrees with for Maya's data.
//!
//! **The tree's memory is the native class's own** (the record describes what it holds, not its layout), so a
//! [`SkillTree`] is Rust state: the natives keep one per `PlayerSkillTree` object in the VM service [`Trees`].
//!
//! **Script restated as oracles only** (architecture R2): [`oracle::can_upgrade`] is `SkillTreeGFxObject.CanUpgradeSkill`,
//! [`oracle::upgrade_cost`] is `WillowPlayerController.GetSkillUpgradeCost`, and [`oracle::server_upgrade`] is the
//! point half of `ServerUpgradeSkill`. The game runs that script, which calls the natives below; the oracles are for a
//! differential test against it (Open: it needs the behavior kernel's script natives) and not for gameplay callers.
//!
//! **Choices where the record is silent, each UNVERIFIED.** The branch's points (unlock rule, `GetBranchState`) count
//! every skill of its tiers; the tier's points (`GetTierState`) count only as many of its skills as the tier's layout
//! row has occupied cells (3 when the branch has no layout). For Maya's three trees every tier has exactly as many
//! skills as occupied cells, so the two readings agree there. After the walk that opens at most one tier, the child
//! branches are checked in the same call. A skill outside every tier (a proficiency) has no tier to be locked, and
//! upgrading or testing it is `NotYet { NotRead }`.

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_attr::eval::{elements, ensure_loaded, field, flag, object, required};
use ow_combat::hit::bind;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{IteratorResult, NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use crate::skills::{DEPTH_BUDGET, SkillError, SkillType, int, read_skill};

/// `WillowPlayerController.InitPlayerSkillTree` in Off (lane IMPL-INIT-PLAYER-SKILL-TREE, decision 2026-11-19-88).
pub mod init;

/// The record of the tree rules.
pub const RECORD: &str = "NATIVE_SKILLS.md sections 2-3";
/// The record for uninitialized `PlayerSkillTree` iterators and `HasTrainedASkillOfType`.
pub const RECORD_UNINIT: &str = "docs/verification/NATIVE_L3_L5_TAIL.md (section 3)";
/// Iterator path for `PlayerSkillTree.AllSkillsOfType`.
pub const ALL_SKILLS_OF_TYPE: &str = "WillowGame.PlayerSkillTree.AllSkillsOfType";
/// Canonical native iterator key for `PlayerSkillTree.AllSkillsOfType(byte,object)` (from PR `#855`).
pub const ALL_SKILLS_OF_TYPE_KEY: &str = "PlayerSkillTree.AllSkillsOfType(byte,object)";
/// Iterator path for `PlayerSkillTree.AllSkills`.
pub const ALL_SKILLS: &str = "WillowGame.PlayerSkillTree.AllSkills";
/// Canonical native iterator key for `PlayerSkillTree.AllSkills(object)`.
pub const ALL_SKILLS_KEY: &str = "PlayerSkillTree.AllSkills(object)";
/// Function path for `PlayerSkillTree.HasTrainedASkillOfType`.
pub const HAS_TRAINED_OF_TYPE: &str = "WillowGame.PlayerSkillTree.HasTrainedASkillOfType";
/// Function path for `PlayerSkillTree.GetActionSkill`.
pub const GET_ACTION_SKILL: &str = "WillowGame.PlayerSkillTree.GetActionSkill";

/// The level below which the skill tree UI refuses a spend (`CanUpgradeSkill`, a constant in the script).
pub const TRAINING_LEVEL: i32 = 5;

/// The cells of a tier row when a branch has no layout object (NATIVE_SKILLS.md 2.3).
pub const DEFAULT_CELLS: usize = 3;

/// One tier of a branch definition.
#[derive(Debug, Clone, PartialEq)]
pub struct TierDef {
    /// `Skills`, in data order.
    pub skills: Vec<ObjRef>,
    /// `PointsToUnlockNextTier`.
    pub points_to_unlock_next: i32,
    /// The sum of `PointsToUnlockNextTier` of every lower tier of the branch (0 for the first).
    pub cumulative: i32,
    /// How many of `skills` count toward the tier's points: the layout row's occupied cells, else 3.
    pub cells: usize,
}

/// One `SkillTreeBranchDefinition`.
#[derive(Debug, Clone, PartialEq)]
pub struct BranchDef {
    pub object: ObjRef,
    /// The index of the parent branch (None for the root).
    pub parent: Option<usize>,
    /// The indices of `Children`.
    pub children: Vec<usize>,
    pub tiers: Vec<TierDef>,
    /// The sum of every tier's `PointsToUnlockNextTier` (the points that open the children).
    pub unlock_total: i32,
}

/// A `SkillTreeDefinition`: the root branch first, then its children depth first, in data order.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeDef {
    pub object: ObjRef,
    pub branches: Vec<BranchDef>,
}

fn checked_add(a: i32, b: i32) -> Result<i32, SkillError> {
    a.checked_add(b)
        .ok_or_else(|| SkillError::bad("a point total overflows"))
}

/// Reads the tree definition `tree` (its `Root` and, recursively, the `Children`; a branch reached twice is refused).
pub fn read_tree(cx: &mut EvalCx<'_>, tree: ObjRef) -> Result<TreeDef, SkillError> {
    ensure_loaded(cx, tree)?;
    let root = object("Root", &required(cx, tree, "Root")?)?
        .ok_or_else(|| SkillError::bad("a skill tree without a root"))?;
    let mut branches = Vec::new();
    read_branch(cx, root, None, &mut branches, 0)?;
    Ok(TreeDef {
        object: tree,
        branches,
    })
}

fn read_branch(
    cx: &mut EvalCx<'_>,
    obj: ObjRef,
    parent: Option<usize>,
    out: &mut Vec<BranchDef>,
    depth: usize,
) -> Result<usize, SkillError> {
    if depth >= DEPTH_BUDGET || out.len() >= DEPTH_BUDGET * DEPTH_BUDGET {
        return Err(SkillError::bad(
            "a skill tree deeper or larger than the budget",
        ));
    }
    if out.iter().any(|b| b.object == obj) {
        return Err(SkillError::bad(
            "a skill tree branch reached twice (a cycle?)",
        ));
    }
    ensure_loaded(cx, obj)?;
    let layout_rows = match object("Layout", &required(cx, obj, "Layout")?)? {
        Some(layout) => {
            ensure_loaded(cx, layout)?;
            let rows = required(cx, layout, "Tiers")?;
            let space = cx.world.parts().space;
            let mut cells = Vec::new();
            for row in elements("Tiers", &rows)? {
                // A static array of bools, one entry per cell: a struct value holds its entries consecutively, and a
                // decoded package struct holds them as one array value (both forms are read).
                let mut n = 0usize;
                for v in static_field(space, row, "bCellIsOccupied")? {
                    let cells: &[Value] = match v {
                        Value::Array(a) => a,
                        one => std::slice::from_ref(one),
                    };
                    for c in cells {
                        if flag("bCellIsOccupied", c)? {
                            n += 1;
                        }
                    }
                }
                cells.push(n);
            }
            Some(cells)
        }
        None => None,
    };
    let tiers_value = required(cx, obj, "Tiers")?;
    let mut tiers = Vec::new();
    let mut cumulative = 0i32;
    {
        let space = cx.world.parts().space;
        for (i, t) in elements("Tiers", &tiers_value)?.iter().enumerate() {
            let skills = elements("Skills", field(space, t, "Skills")?)?
                .iter()
                .map(|s| object("Skills", s))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect();
            let points = int(
                "PointsToUnlockNextTier",
                field(space, t, "PointsToUnlockNextTier")?,
            )?;
            let cells = match &layout_rows {
                Some(rows) => *rows.get(i).ok_or_else(|| {
                    SkillError::bad(format!("the branch layout has no row for tier {i}"))
                })?,
                None => DEFAULT_CELLS,
            };
            tiers.push(TierDef {
                skills,
                points_to_unlock_next: points,
                cumulative,
                cells,
            });
            cumulative = checked_add(cumulative, points)?;
        }
    }
    let index = out.len();
    out.push(BranchDef {
        object: obj,
        parent,
        children: Vec::new(),
        tiers,
        unlock_total: cumulative,
    });
    let children = elements("Children", &required(cx, obj, "Children")?)?
        .iter()
        .map(|c| object("Children", c))
        .collect::<Result<Vec<_>, _>>()?;
    for c in children.into_iter().flatten() {
        let child = read_branch(cx, c, Some(index), out, depth + 1)?;
        out[index].children.push(child);
    }
    Ok(index)
}

/// One skill the tree holds.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeSkill {
    pub definition: ObjRef,
    pub skill_type: SkillType,
    pub max_grade: i32,
    pub default_grade: i32,
    /// `(branch, tier)`; `None` for a proficiency appended from the globals.
    pub place: Option<(usize, usize)>,
    pub grade: i32,
}

/// `SkillTreeSkillStateData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillStateData {
    pub definition: ObjRef,
    /// `ParentBranchDefinition`'s branch index.
    pub branch: usize,
    pub tier: usize,
    pub grade: i32,
    pub unlocked: bool,
}

/// `SkillTreeBranchStateData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BranchStateData {
    pub points: i32,
    /// The sum of the maximum grades of the branch's skills.
    pub max_points: i32,
    /// The first tier's flag.
    pub unlocked: bool,
}

/// `SkillTreeTierStateData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierStateData {
    pub points: i32,
    pub unlocked: bool,
}

/// The runtime tree of one player (the native's private memory, as the record describes it). The fields are private
/// so the tier flags always match the definition's shape; every index into them is checked.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillTree {
    def: TreeDef,
    /// Every skill: the branches' skills in tree order, then the proficiencies.
    skills: Vec<TreeSkill>,
    /// One flag per tier, per branch.
    unlocked: Vec<Vec<bool>>,
    /// The first skill of type Action found at build time.
    action_skill: Option<ObjRef>,
    /// Whether the globals' proficiency skills were given to [`SkillTree::initialize`]. When not, a proficiency is
    /// missing from the tree for a reason this crate cannot see, so every answer that depends on one is `NotYet`.
    proficiencies_read: bool,
}

fn no_proficiencies(what: &str) -> SkillError {
    NotYet::not_read(
        format!(
            "{what}: this tree was built without the globals' proficiency skills (the field is not named in the record)"
        ),
        RECORD,
    )
    .into()
}

impl SkillTree {
    /// `PlayerSkillTree.Initialize(Definition)`: builds the records from `def`, appends `proficiencies` (the globals'
    /// proficiency skills; `None` when they are not read, the native's case, which makes every answer about a
    /// proficiency `NotYet`), records the action skill, then resets without proficiency preservation (every grade at
    /// its `DefaultStartingGrade`, only the root's first tier unlocked).
    pub fn initialize(
        cx: &mut EvalCx<'_>,
        def: TreeDef,
        proficiencies: Option<&[ObjRef]>,
    ) -> Result<SkillTree, SkillError> {
        let mut skills = Vec::new();
        for (b, branch) in def.branches.iter().enumerate() {
            for (t, tier) in branch.tiers.iter().enumerate() {
                for &s in &tier.skills {
                    skills.push(tree_skill(cx, s, Some((b, t)))?);
                }
            }
        }
        for &p in proficiencies.unwrap_or(&[]) {
            skills.push(tree_skill(cx, p, None)?);
        }
        let action_skill = skills
            .iter()
            .find(|s| s.skill_type == SkillType::Action)
            .map(|s| s.definition);
        let unlocked = def
            .branches
            .iter()
            .map(|b| vec![false; b.tiers.len()])
            .collect();
        let mut tree = SkillTree {
            def,
            skills,
            unlocked,
            action_skill,
            proficiencies_read: proficiencies.is_some(),
        };
        tree.reset(false)?;
        Ok(tree)
    }

    /// The definition the tree was built from.
    pub fn def(&self) -> &TreeDef {
        &self.def
    }

    /// Every skill the tree holds.
    pub fn skills(&self) -> &[TreeSkill] {
        &self.skills
    }

    /// The tree's recorded action skill (`GetActionSkill`).
    pub fn action_skill(&self) -> Option<ObjRef> {
        self.action_skill
    }

    /// Whether tier `t` of branch `b` is unlocked (`None` for a tier the tree does not have).
    pub fn unlocked(&self, b: usize, t: usize) -> Option<bool> {
        self.unlocked.get(b).and_then(|x| x.get(t)).copied()
    }

    fn flag(&self, b: usize, t: usize) -> Result<bool, SkillError> {
        self.unlocked(b, t)
            .ok_or_else(|| SkillError::bad("a tier the tree does not have"))
    }

    fn index(&self, skill: ObjRef) -> Option<usize> {
        self.skills.iter().position(|s| s.definition == skill)
    }

    /// For a skill the tree does not hold: `NotYet` when the tree lacks its proficiencies and the skill is one (it
    /// may belong to the tree), else the native's "not in this tree".
    fn unknown(&self, cx: &mut EvalCx<'_>, skill: ObjRef, what: &str) -> Result<(), SkillError> {
        if !self.proficiencies_read {
            ensure_loaded(cx, skill)?;
            guard_skill_props(cx, skill, &["SkillType"], what)?;
            if read_skill(cx, skill)?.skill_type == SkillType::Proficiency {
                return Err(no_proficiencies(what));
            }
        }
        Ok(())
    }

    /// The internal reset (NATIVE_SKILLS.md 3.1): every grade to its `DefaultStartingGrade` (proficiencies keep
    /// theirs when `ignore_proficiencies`), every tier locked, then the root's first tier unlocked. Returns the refund:
    /// the points spent before minus after. A `DefaultStartingGrade` outside `0..=MaxGrade` is bad data, refused
    /// before anything changes (the record does not say the reset clamps it).
    pub fn reset(&mut self, ignore_proficiencies: bool) -> Result<i32, SkillError> {
        if let Some(s) = self
            .skills
            .iter()
            .find(|s| s.default_grade < 0 || s.default_grade > s.max_grade.max(0))
        {
            return Err(SkillError::bad(format!(
                "DefaultStartingGrade {} outside 0..={}",
                s.default_grade, s.max_grade
            )));
        }
        let before = self.points_spent()?;
        for s in &mut self.skills {
            if ignore_proficiencies && s.skill_type == SkillType::Proficiency {
                continue;
            }
            s.grade = s.default_grade;
        }
        for tiers in &mut self.unlocked {
            tiers.iter_mut().for_each(|t| *t = false);
        }
        if let Some(first) = self.unlocked.first_mut().and_then(|t| t.first_mut()) {
            *first = true;
        }
        let after = self.points_spent()?;
        before
            .checked_sub(after)
            .ok_or_else(|| SkillError::bad("a refund overflows"))
    }

    /// The points in branch `b`: the grades of every skill of its tiers.
    pub fn branch_points(&self, b: usize) -> Result<i32, SkillError> {
        let mut sum = 0i32;
        for s in &self.skills {
            if matches!(s.place, Some((sb, _)) if sb == b) {
                sum = checked_add(sum, s.grade)?;
            }
        }
        Ok(sum)
    }

    /// The points in tier `t` of branch `b`: the grades of its first `cells` skills (module documentation).
    pub fn tier_points(&self, b: usize, t: usize) -> Result<i32, SkillError> {
        let tier = self
            .def
            .branches
            .get(b)
            .and_then(|x| x.tiers.get(t))
            .ok_or_else(|| SkillError::bad("no such tier"))?;
        let mut sum = 0i32;
        for d in tier.skills.iter().take(tier.cells) {
            if let Some(s) = self.index(*d).and_then(|i| self.skills.get(i)) {
                sum = checked_add(sum, s.grade)?;
            }
        }
        Ok(sum)
    }

    /// `GetSkillPointsSpentInTree()`: the sum of every branch's points (proficiencies excluded).
    pub fn points_spent(&self) -> Result<i32, SkillError> {
        let mut sum = 0i32;
        for b in 0..self.def.branches.len() {
            sum = checked_add(sum, self.branch_points(b)?)?;
        }
        Ok(sum)
    }

    /// The unlock rule of NATIVE_SKILLS.md 2.3 for branch `b`: at the first locked tier, unlock it when the branch's
    /// points reach its cumulative requirement, and stop either way (one tier per call); then, when every tier is
    /// unlocked and the branch holds its unlock total, unlock the first tier of every child. A branch the tree does
    /// not have is bad data.
    ///
    /// A branch whose first tier is locked opens nothing itself: that tier opens only by the reset (the root) or by
    /// its parent (the record), so the walk starts once it is open. (Read so because a first tier's cumulative
    /// requirement is 0, and a walk from it would open it on the first grade the load path sets.)
    pub fn run_unlock(&mut self, b: usize) -> Result<(), SkillError> {
        let branch = self
            .def
            .branches
            .get(b)
            .ok_or_else(|| SkillError::bad("a branch the tree does not have"))?
            .clone();
        let flags = self
            .unlocked
            .get(b)
            .ok_or_else(|| SkillError::bad("a branch the tree does not have"))?;
        if !flags.first().copied().unwrap_or(false) {
            return Ok(());
        }
        let first_locked = flags.iter().position(|u| !u);
        let points = self.branch_points(b)?;
        if let Some(t) = first_locked {
            let need = branch
                .tiers
                .get(t)
                .ok_or_else(|| SkillError::bad("a tier the tree does not have"))?
                .cumulative;
            if points >= need
                && let Some(f) = self.unlocked.get_mut(b).and_then(|x| x.get_mut(t))
            {
                *f = true;
            }
        }
        let all = self.unlocked.get(b).is_some_and(|x| x.iter().all(|u| *u));
        if all && points >= branch.unlock_total {
            for &c in &branch.children {
                let flags = self
                    .unlocked
                    .get_mut(c)
                    .ok_or_else(|| SkillError::bad("a child branch the tree does not have"))?;
                if let Some(f) = flags.first_mut() {
                    *f = true;
                }
            }
        }
        Ok(())
    }

    /// `SetSkillGrade(Skill, Grade)`: clamped to `0..=MaxGrade`; when it changed, the unlock rule of the skill's
    /// branch runs and the answer is true. False for an unknown skill or an unchanged grade (`NotYet` for an unknown
    /// proficiency on a tree built without them, so a saved grade is not dropped silently). No tier check (the load
    /// and replay path).
    pub fn set_grade(
        &mut self,
        cx: &mut EvalCx<'_>,
        skill: ObjRef,
        grade: i32,
    ) -> Result<bool, SkillError> {
        let Some(i) = self.index(skill) else {
            self.unknown(cx, skill, "SetSkillGrade")?;
            return Ok(false);
        };
        let s = &mut self.skills[i];
        let new = grade.clamp(0, s.max_grade.max(0));
        if new == s.grade {
            return Ok(false);
        }
        s.grade = new;
        if let Some((b, _)) = s.place {
            self.run_unlock(b)?;
        }
        Ok(true)
    }

    /// `UpgradeSkill(Skill)`: false (no change) for a skill not in the tree, a locked tier or a maxed skill;
    /// otherwise grade + 1 through [`SkillTree::set_grade`]. A proficiency (no tier) is `NotYet { NotRead }`, and so
    /// is an unknown proficiency on a tree built without them.
    pub fn upgrade(&mut self, cx: &mut EvalCx<'_>, skill: ObjRef) -> Result<bool, SkillError> {
        let Some(i) = self.index(skill) else {
            self.unknown(cx, skill, "UpgradeSkill")?;
            return Ok(false);
        };
        let s = &self.skills[i];
        let Some((b, t)) = s.place else {
            return Err(NotYet::not_read(
                "UpgradeSkill on a skill outside every tier (a proficiency)",
                RECORD,
            )
            .into());
        };
        if !self.flag(b, t)? || s.grade >= s.max_grade {
            return Ok(false);
        }
        let next = s
            .grade
            .checked_add(1)
            .ok_or_else(|| SkillError::bad("a grade overflows"))?;
        self.set_grade(cx, skill, next)
    }

    /// `GetSkillState(Skill, out State)`; `None` for a skill the tree does not know (`NotYet` for an unknown
    /// proficiency on a tree built without them). A proficiency is `NotYet { NotRead }` (no branch or tier to report).
    pub fn skill_state(
        &self,
        cx: &mut EvalCx<'_>,
        skill: ObjRef,
    ) -> Result<Option<SkillStateData>, SkillError> {
        let Some(i) = self.index(skill) else {
            self.unknown(cx, skill, "GetSkillState")?;
            return Ok(None);
        };
        let s = &self.skills[i];
        let Some((b, t)) = s.place else {
            return Err(NotYet::not_read(
                "GetSkillState of a skill outside every tier (a proficiency)",
                RECORD,
            )
            .into());
        };
        Ok(Some(SkillStateData {
            definition: s.definition,
            branch: b,
            tier: t,
            grade: s.grade,
            unlocked: self.flag(b, t)?,
        }))
    }

    /// `GetBranchState(Branch, out State)`; `None` for a branch the tree does not know.
    pub fn branch_state(&self, branch: ObjRef) -> Result<Option<BranchStateData>, SkillError> {
        let Some(b) = self.def.branches.iter().position(|x| x.object == branch) else {
            return Ok(None);
        };
        let mut max_points = 0i32;
        for s in &self.skills {
            if matches!(s.place, Some((sb, _)) if sb == b) {
                max_points = checked_add(max_points, s.max_grade)?;
            }
        }
        Ok(Some(BranchStateData {
            points: self.branch_points(b)?,
            max_points,
            unlocked: self.unlocked(b, 0).unwrap_or(false),
        }))
    }

    /// `GetTierState(Branch, Tier, out State)`; `None` for an unknown branch or tier.
    pub fn tier_state(
        &self,
        branch: ObjRef,
        tier: usize,
    ) -> Result<Option<TierStateData>, SkillError> {
        let Some(b) = self.def.branches.iter().position(|x| x.object == branch) else {
            return Ok(None);
        };
        let Some(unlocked) = self.unlocked(b, tier) else {
            return Ok(None);
        };
        Ok(Some(TierStateData {
            points: self.tier_points(b, tier)?,
            unlocked,
        }))
    }

    /// `AllSkillsOfType(Type, out SkillDef)` (`NATIVE_SKILLS.md` §3, PR #881 r1 finding 6): returns the tree's skill
    /// definitions of type `t` in tree order. Refuses `SkillType::Proficiency` with [`no_proficiencies`] when the tree
    /// was built without the globals' proficiency skills.
    pub fn skills_of_type(&self, t: SkillType) -> Result<Vec<ObjRef>, SkillError> {
        if t == SkillType::Proficiency && !self.proficiencies_read {
            return Err(no_proficiencies("AllSkillsOfType(Proficiency)"));
        }
        Ok(self
            .skills
            .iter()
            .filter(|s| s.skill_type == t)
            .map(|s| s.definition)
            .collect())
    }

    /// `HasTrainedASkillOfType(Type)`: a skill of that type with grade above 0 whose tier is unlocked. A skill outside
    /// every tier of that type is `NotYet { NotRead }`, and so is the Proficiency type on a tree built without them.
    pub fn has_trained_of_type(&self, t: SkillType) -> Result<bool, SkillError> {
        if t == SkillType::Proficiency && !self.proficiencies_read {
            return Err(no_proficiencies("HasTrainedASkillOfType(Proficiency)"));
        }
        for s in self
            .skills
            .iter()
            .filter(|s| s.skill_type == t && s.grade > 0)
        {
            match s.place {
                Some((b, tier)) if self.flag(b, tier)? => return Ok(true),
                Some(_) => {}
                None => {
                    return Err(NotYet::not_read(
                        "HasTrainedASkillOfType for a skill outside every tier",
                        RECORD,
                    )
                    .into());
                }
            }
        }
        Ok(false)
    }

    /// The first `SKILL_TYPE_Proficiency` skill in this tree with `grade > 0` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md`
    /// section 3.4, UNVERIFIED). Refuses `NotYet { NotRead }` when the tree was built without the globals' proficiency
    /// skills.
    pub fn current_proficiency_skill(&self) -> Result<Option<ObjRef>, SkillError> {
        if !self.proficiencies_read {
            return Err(no_proficiencies("CurrentProficiencySkillAttributeContextResolver"));
        }
        Ok(self
            .skills
            .iter()
            .find(|s| s.skill_type == SkillType::Proficiency && s.grade > 0)
            .map(|s| s.definition))
    }

    /// The tree's grade of `skill`: `None` when the tree does not hold it (`NotYet` for an unknown proficiency on a
    /// tree built without them).
    pub fn grade(&self, cx: &mut EvalCx<'_>, skill: ObjRef) -> Result<Option<i32>, SkillError> {
        match self.index(skill) {
            Some(i) => Ok(Some(self.skills[i].grade)),
            None => {
                self.unknown(cx, skill, "the tree's grade")?;
                Ok(None)
            }
        }
    }
}

/// Fields of a `SkillDefinition` that [`tree_skill`] caches into a [`TreeSkill`] record.
const TREE_SKILL_PROPS: &[&str] = &["SkillType", "MaxGrade", "DefaultStartingGrade"];

/// Refuses in `ParityMode::Off` when any property in `names` on `skill` (or inherited from its archetype chain) was
/// skipped during package decode so tainted fallback slots never become cached tree state.
fn guard_skill_props(
    cx: &mut EvalCx<'_>,
    skill: ObjRef,
    names: &[&str],
    what: &str,
) -> Result<(), SkillError> {
    let ow_attr::api::WorldParts { space, defs, .. } = cx.world.parts();
    let Some(defs) = defs else {
        return Ok(());
    };
    if defs.mode() != ParityMode::Off {
        return Ok(());
    }
    let class = space.heap.get(skill)?.class;
    for &name in names {
        if let Some(p) = space.prop(class, name)
            && defs.is_skipped_or_inherited(space, skill, p)
        {
            return Err(NotYet::not_read(
                format!("{what}: SkillDefinition.{name} was skipped during decode"),
                RECORD,
            )
            .into());
        }
    }
    Ok(())
}

/// Read-only, load-free preflight check for already-resident skill definitions in `ParityMode::Off`: refuses before
/// any store load if a resident skill already has a skipped cached-record field.
fn guard_resident_skill_props(vm: &Vm, skill: ObjRef, what: &str) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, skill) || vm.defs.is_failed(&vm.space, skill) {
        return Ok(());
    }
    let class = vm.space.heap.get(skill)?.class;
    for &name in TREE_SKILL_PROPS {
        if let Some(p) = vm.space.prop(class, name)
            && vm.defs.is_skipped_or_inherited(&vm.space, skill, p)
        {
            return Err(NotYet::not_read(
                format!("{what}: SkillDefinition.{name} was skipped during decode"),
                RECORD,
            )
            .into());
        }
    }
    Ok(())
}

fn tree_skill(
    cx: &mut EvalCx<'_>,
    s: ObjRef,
    place: Option<(usize, usize)>,
) -> Result<TreeSkill, SkillError> {
    ensure_loaded(cx, s)?;
    guard_skill_props(cx, s, TREE_SKILL_PROPS, "PlayerSkillTree.Initialize")?;
    let def = read_skill(cx, s)?;
    Ok(TreeSkill {
        definition: s,
        skill_type: def.skill_type,
        max_grade: def.max_grade,
        default_grade: def.default_starting_grade,
        place,
        grade: 0,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Script restated (module documentation)
// ---------------------------------------------------------------------------------------------------------------

/// **Oracles, not for gameplay callers.** `SkillTreeGFxObject.CanUpgradeSkill`, `GetSkillUpgradeCost` and the point
/// half of `ServerUpgradeSkill` are world-only installed script, which the game runs (architecture R2). These restate
/// them for a differential test against that script (Open); nothing compares them with it yet, so no gameplay code may
/// call them in its place.
pub mod oracle {
    use super::*;

    /// `ESkillTreeFailureReason` (the UI's answer).
    #[non_exhaustive]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum UpgradeFailure {
        NoSkillPoints,
        SkillLocked,
        SkillMaxed,
        DataIssue,
        NoFailure,
    }

    /// `SkillTreeGFxObject.CanUpgradeSkill`, in its order: no state for the skill, a data issue; a locked tier or a
    /// player below level 5, locked; at `MaxGrade`, maxed; no unspent points, none; otherwise no failure.
    pub fn can_upgrade(
        cx: &mut EvalCx<'_>,
        tree: &SkillTree,
        skill: ObjRef,
        exp_level: i32,
        points: i32,
    ) -> Result<UpgradeFailure, SkillError> {
        let Some(state) = tree.skill_state(cx, skill)? else {
            return Ok(UpgradeFailure::DataIssue);
        };
        if !state.unlocked || exp_level < TRAINING_LEVEL {
            return Ok(UpgradeFailure::SkillLocked);
        }
        let max = tree
            .skills
            .iter()
            .find(|s| s.definition == skill)
            .map(|s| s.max_grade)
            .unwrap_or(0);
        if state.grade >= max {
            return Ok(UpgradeFailure::SkillMaxed);
        }
        if points <= 0 {
            return Ok(UpgradeFailure::NoSkillPoints);
        }
        Ok(UpgradeFailure::NoFailure)
    }

    /// `GetSkillUpgradeCost`: 0 for a Proficiency skill, otherwise 1.
    pub fn upgrade_cost(t: SkillType) -> i32 {
        if t == SkillType::Proficiency { 0 } else { 1 }
    }

    /// The point half of `ServerUpgradeSkill(Skill)`: with at least the cost unspent, `UpgradeSkill`; only on true is the
    /// cost subtracted. Returns the new grade, or `None` when nothing changed. The grade's effects and the client update
    /// that follow in the script are the skill manager's ([`crate::action_skill`]).
    pub fn server_upgrade(
        cx: &mut EvalCx<'_>,
        tree: &mut SkillTree,
        skill: ObjRef,
        points: &mut i32,
    ) -> Result<Option<i32>, SkillError> {
        let Some(i) = tree.index(skill) else {
            tree.unknown(cx, skill, "ServerUpgradeSkill")?;
            return Ok(None);
        };
        let cost = upgrade_cost(tree.skills[i].skill_type);
        if *points < cost || !tree.upgrade(cx, skill)? {
            return Ok(None);
        }
        *points = points
            .checked_sub(cost)
            .ok_or_else(|| SkillError::bad("the points underflow"))?;
        tree.grade(cx, skill)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

/// The trees of the world's `PlayerSkillTree` objects (a VM service).
#[derive(Debug, Default)]
pub struct Trees {
    trees: Vec<(ObjRef, SkillTree)>,
}

impl Trees {
    pub fn get(&self, tree: ObjRef) -> Option<&SkillTree> {
        self.trees.iter().find(|(o, _)| *o == tree).map(|(_, t)| t)
    }
    pub fn get_mut(&mut self, tree: ObjRef) -> Option<&mut SkillTree> {
        self.trees
            .iter_mut()
            .find(|(o, _)| *o == tree)
            .map(|(_, t)| t)
    }
    /// Sets the tree of `object` (replacing one there).
    pub fn put(&mut self, object: ObjRef, tree: SkillTree) {
        match self.get_mut(object) {
            Some(t) => *t = tree,
            None => self.trees.push((object, tree)),
        }
    }
}

/// The VM's [`Trees`] service, added empty on first use.
pub fn install(vm: &mut Vm) -> Result<Rc<RefCell<Trees>>, VmError> {
    match vm.service::<Trees>() {
        Some(t) => Ok(t),
        None => vm.add_service(Trees::default()),
    }
}

/// The function paths this module binds, by path (`ow_combat::hit::bind`: the key is the loaded declaration's, a
/// function the VM does not declare is skipped, and the first binding of a key wins).
pub const NATIVE_PATHS: [&str; 6] = [
    "WillowGame.PlayerSkillTree.Initialize",
    "WillowGame.PlayerSkillTree.UpgradeSkill",
    "WillowGame.PlayerSkillTree.SetSkillGrade",
    "WillowGame.PlayerSkillTree.GetSkillPointsSpentInTree",
    "WillowGame.PlayerSkillTree.GetActionSkill",
    "WillowGame.PlayerSkillTree.HasTrainedASkillOfType",
];

fn this_tree(c: &NativeCall<'_>, key: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| VmError::Script {
        function: key.to_string(),
        message: "called without a skill tree".to_string(),
    })
}

/// Runs `f` on the tree of `this`; a tree object that was never initialized is `NotYet { NotRead }` (what an
/// uninitialized native tree answers is not read).
fn with_tree<R>(
    c: &mut NativeCall<'_>,
    key: &str,
    f: impl FnOnce(&mut EvalCx<'_>, &mut SkillTree) -> Result<R, SkillError>,
) -> Result<R, VmError> {
    let this = this_tree(c, key)?;
    let trees = install(c.vm)?;
    let mut trees = trees
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
    match trees.get_mut(this) {
        Some(t) => {
            let mut cx = EvalCx::new(&mut *c.vm);
            Ok(f(&mut cx, t)?)
        }
        None => Err(NotYet::not_read(
            format!("{key} on a PlayerSkillTree that was never initialized"),
            RECORD,
        )
        .into()),
    }
}

fn obj_arg(c: &NativeCall<'_>, i: usize) -> Result<Option<ObjRef>, VmError> {
    match c.arg(i)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(VmError::Script {
            function: "ow-skills".to_string(),
            message: format!(
                "argument {i}: expected an object, found {}",
                other.kind_name()
            ),
        }),
    }
}

/// The skill type of enum byte `b` (`ESkillType` Passive 0 .. Proficiency 4, NATIVE_SKILLS.md "Enums").
fn skill_type_of_byte(b: u8) -> Option<SkillType> {
    Some(match b {
        0 => SkillType::Passive,
        1 => SkillType::Action,
        2 => SkillType::ActionAugment,
        3 => SkillType::Kill,
        4 => SkillType::Proficiency,
        _ => return None,
    })
}

fn require_resident_tree(vm: &Vm, this: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(this)?;
    let short_slots = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if short_slots || vm.defs.is_unloaded(&vm.space, this) || vm.defs.is_failed(&vm.space, this) {
        return Err(NotYet::not_read(
            format!("{what}: PlayerSkillTree is not resident (a load is a write)"),
            RECORD_UNINIT,
        )
        .into());
    }
    Ok(())
}

/// Validates reflected `Skills` and `FirstSkillTypeIndex` declarations when present on `this`'s class, returning
/// whether a declared reflected `Skills` array is currently non-empty. Write-free and load-free.
fn validate_tree_query_layout(
    vm: &Vm,
    this: ObjRef,
    skill_type_byte: Option<u8>,
    what: &str,
) -> Result<bool, VmError> {
    let class = vm.space.heap.get(this)?.class;
    let mut reflected_non_empty = false;
    if let Some(p_skills) = vm.space.prop(class, "Skills") {
        let Some(decl) = vm.space.classes.decl(p_skills) else {
            return Err(VmError::Script {
                function: what.to_string(),
                message: "Skills has no declaration".to_string(),
            });
        };
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Array(_)) {
            return Err(VmError::Script {
                function: what.to_string(),
                message: "Skills is not declared as a dynamic array".to_string(),
            });
        }
        match vm.space.read(this, PropAddr::scalar(p_skills))? {
            Value::Array(items) => reflected_non_empty = !items.is_empty(),
            other => {
                return Err(VmError::Script {
                    function: what.to_string(),
                    message: format!("Skills holds {}, not an array", other.kind_name()),
                });
            }
        }
    }
    if let Some(b) = skill_type_byte
        && let Some(p_idx) = vm.space.prop(class, "FirstSkillTypeIndex")
    {
        let Some(decl) = vm.space.classes.decl(p_idx) else {
            return Err(VmError::Script {
                function: what.to_string(),
                message: "FirstSkillTypeIndex has no declaration".to_string(),
            });
        };
        if !matches!(decl.kind, PropKind::Int) {
            return Err(VmError::Script {
                function: what.to_string(),
                message: "FirstSkillTypeIndex is not declared as an int array".to_string(),
            });
        }
        if usize::from(b) >= usize::try_from(decl.array_dim).unwrap_or(0) {
            return Err(VmError::Script {
                function: what.to_string(),
                message: format!(
                    "SkillType {b} is outside FirstSkillTypeIndex[{}]",
                    decl.array_dim
                ),
            });
        }
    }
    Ok(reflected_non_empty)
}

/// Marker service ensuring [`register_initialize`] is idempotent when both [`Pack`] and [`init::Pack`] register
/// on one VM.
struct InitializeBound;

/// Record for the cached, class-checked `WillowGlobals.TheGlobalsDefinition` lookup rule in `ParityMode::Off`.
const GLOBALS_RECORD: &str = "NATIVE_WILLOW_GLOBALS.md section 4";

/// Reads the authoritative proficiency skill list from the world's cached, class-checked
/// `WillowGlobals.TheGlobalsDefinition.WeaponProficiencySkills` for `PlayerSkillTree.Initialize` in `ParityMode::Off`
/// (`NATIVE_SKILLS.md` section 3, `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 3.4,
/// `NATIVE_WILLOW_GLOBALS.md` sections 4 and 6.2–6.3, **UNVERIFIED**).
///
/// Strictly read-only and load-free (`&Vm`): never triggers cold `DefaultGlobalsDefinitionName` loading or lazy
/// `DefStore` loads. When the world records a globals object with `TheGlobalsDefinition` unset, pointing to an
/// unloaded handle, or pointing to a non-`GlobalsDefinition` object, refuses write-free and load-free with
/// `NotYet { NotRead }` matching `NATIVE_WILLOW_GLOBALS.md` section 6.2 step 3. Returns `Ok(None)` when the world
/// has no globals object or the definition schema omits `TheGlobalsDefinition` / `WeaponProficiencySkills`
/// (preserving `proficiencies_read == false` so proficiency queries refuse with `NotRead` rather than guessing).
fn read_globals_proficiencies(vm: &Vm, what: &str) -> Result<Option<Vec<ObjRef>>, VmError> {
    use ow_world::query::WorldQuery;

    let Some(query_svc) = vm.service::<WorldQuery>() else {
        return Ok(None);
    };
    let globals = query_svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("ow_world::query::WorldQuery"))?
        .globals();
    let Some(globals) = globals else {
        return Ok(None);
    };
    if vm.defs.is_unloaded(&vm.space, globals) {
        return Err(NotYet::not_read(
            format!("{what}: the world's globals object is not loaded (a load is a write)"),
            GLOBALS_RECORD,
        )
        .into());
    }
    if vm.defs.is_failed(&vm.space, globals) {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "the world's globals object failed to load".to_string(),
        });
    }

    let globals_class = vm.space.heap.get(globals)?.class;
    if let Some(wg_class) = vm.space.classes.by_path("WillowGame.WillowGlobals")
        && !vm.space.classes.is_child_of(globals_class, wg_class)
    {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "the world's globals object is not a WillowGame.WillowGlobals".to_string(),
        });
    }

    let Some(p_gd) = vm.space.prop(globals_class, "TheGlobalsDefinition") else {
        return Ok(None);
    };
    let Some(decl) = vm.space.classes.decl(p_gd) else {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "TheGlobalsDefinition has no declaration".to_string(),
        });
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "TheGlobalsDefinition is not declared as a scalar object reference".to_string(),
        });
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, globals, p_gd) {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals.TheGlobalsDefinition was skipped during decode"),
            RECORD,
        )
        .into());
    }
    let first_load = || -> VmError {
        NotYet::not_read(
            "the globals definition's first load, which numbers the challenge list",
            GLOBALS_RECORD,
        )
        .into()
    };
    let gdef = match vm.space.read(globals, PropAddr::scalar(p_gd))? {
        Value::Object(Some(o)) => *o,
        Value::Object(None) | Value::None => return Err(first_load()),
        other => {
            return Err(VmError::Script {
                function: what.to_string(),
                message: format!("TheGlobalsDefinition holds {}, expected object", other.kind_name()),
            });
        }
    };

    if vm.defs.is_unloaded(&vm.space, gdef) {
        return Err(NotYet::not_read(
            "the globals definition's lazy load (the handle is not loaded, and a load is a write)",
            GLOBALS_RECORD,
        )
        .into());
    }
    if vm.defs.is_failed(&vm.space, gdef) {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "TheGlobalsDefinition failed to load".to_string(),
        });
    }

    let gdef_class = vm.space.heap.get(gdef)?.class;
    match vm.space.classes.by_path("WillowGame.GlobalsDefinition") {
        Some(gd_base) if vm.space.classes.is_child_of(gdef_class, gd_base) => {}
        Some(_) => return Err(first_load()),
        None if !vm.defs.packages().paths_named("WillowGame").is_empty() => {
            return Err(NotYet::not_read(
                "the class WillowGame.GlobalsDefinition, not loaded (a class load is a write)",
                GLOBALS_RECORD,
            )
            .into());
        }
        None => return Err(first_load()),
    }

    let Some(p_prof) = vm.space.prop(gdef_class, "WeaponProficiencySkills") else {
        return Ok(None);
    };
    let Some(decl) = vm.space.classes.decl(p_prof) else {
        return Err(VmError::Script {
            function: what.to_string(),
            message: "WeaponProficiencySkills has no declaration".to_string(),
        });
    };
    if decl.array_dim != 1
        || !matches!(&decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    {
        return Err(VmError::Script {
            function: what.to_string(),
            message: format!(
                "WeaponProficiencySkills is declared as {:?}[{}], expected array of object references",
                decl.kind, decl.array_dim
            ),
        });
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, gdef, p_prof) {
        return Err(NotYet::not_read(
            format!("{what}: GlobalsDefinition.WeaponProficiencySkills was skipped during decode"),
            RECORD,
        )
        .into());
    }
    let val = vm.space.read(gdef, PropAddr::scalar(p_prof))?;
    let Some(items) = val.elements() else {
        return Err(VmError::Script {
            function: what.to_string(),
            message: format!("WeaponProficiencySkills holds {}, expected array", val.kind_name()),
        });
    };
    let mut profs = Vec::with_capacity(items.len());
    for entry in items {
        match entry {
            Value::Object(Some(o)) => profs.push(*o),
            Value::Object(None) | Value::None => {}
            other => {
                return Err(VmError::Script {
                    function: what.to_string(),
                    message: format!(
                        "WeaponProficiencySkills entry holds {}, expected object reference",
                        other.kind_name()
                    ),
                });
            }
        }
    }
    Ok(Some(profs))
}

/// Binds `WillowGame.PlayerSkillTree.Initialize` idempotently (zero duplicate keys and zero `native_shadows()`
/// when both [`Pack`] and [`init::Pack`] register on one VM).
pub fn register_initialize(vm: &mut Vm) -> Result<(), VmError> {
    if vm.service::<InitializeBound>().is_some() {
        return Ok(());
    }
    install(vm)?;
    let init = NATIVE_PATHS[0];
    bind(
        vm,
        init,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let this = this_tree(c, init)?;
            let trees = install(c.vm)?;
            if trees
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?
                .get(this)
                .is_some()
            {
                return Ok(Value::None);
            }
            let Some(def) = obj_arg(c, 0)? else {
                return Err(NotYet::not_read(
                    "PlayerSkillTree.Initialize with no definition",
                    RECORD,
                )
                .into());
            };
            let writes_before = c.vm.space.heap.committed_writes();
            let loads_before = c.vm.defs.load_transitions();
            let profs = if c.vm.parity == ParityMode::Off {
                let profs = read_globals_proficiencies(c.vm, init)?;
                if let Some(list) = profs.as_deref() {
                    for &p in list {
                        guard_resident_skill_props(c.vm, p, init)?;
                    }
                }
                profs
            } else {
                None
            };
            let built: Result<SkillTree, VmError> = (|| {
                let mut cx = EvalCx::new(&mut *c.vm);
                let d = read_tree(&mut cx, def)?;
                Ok(SkillTree::initialize(&mut cx, d, profs.as_deref())?)
            })();
            let tree = match built {
                Ok(t) => t,
                Err(VmError::NotYet(n))
                    if c.vm.parity == ParityMode::Off
                        && (c.vm.space.heap.committed_writes() != writes_before
                            || c.vm.defs.load_transitions() != loads_before) =>
                {
                    return Err(n.after_partial_writes().into());
                }
                Err(e) => return Err(e),
            };
            trees
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?
                .put(this, tree);
            Ok(Value::None)
        }),
    )?;
    if let Ok(id) = vm.find_function(init)
        && vm.is_bound_unaudited(id)
    {
        vm.add_service(InitializeBound)?;
    }
    Ok(())
}

/// Marker service ensuring [`register_has_trained_a_skill_of_type`] is idempotent when both [`Pack`] and
/// [`init::Pack`] register on one VM.
struct HasTrainedASkillOfTypeBound;

/// Binds `WillowGame.PlayerSkillTree.HasTrainedASkillOfType` idempotently (zero duplicate keys and zero
/// `native_shadows()` when both [`Pack`] and [`init::Pack`] register on one VM). In `ParityMode::Off` uses the
/// uninitialized-safe query handler; `ParityMode::Reference` keeps the initialized-tree-only handler.
pub fn register_has_trained_a_skill_of_type(vm: &mut Vm) -> Result<(), VmError> {
    if vm.service::<HasTrainedASkillOfTypeBound>().is_some() {
        return Ok(());
    }
    install(vm)?;
    let trained = NATIVE_PATHS[5];
    if vm.parity == ParityMode::Off {
        bind(vm, trained, Rc::new(has_trained_of_type_native))?;
    } else {
        bind(
            vm,
            trained,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let (_, t) = parse_skill_type_arg(c, trained)?;
                with_tree(c, trained, |_, tree| {
                    Ok(Value::Bool(tree.has_trained_of_type(t)?))
                })
            }),
        )?;
    }
    if let Ok(id) = vm.find_function(trained)
        && vm.is_bound_unaudited(id)
    {
        vm.add_service(HasTrainedASkillOfTypeBound)?;
    }
    Ok(())
}

fn parse_skill_type_arg(c: &NativeCall<'_>, what: &str) -> Result<(u8, SkillType), VmError> {
    let b = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => {
            return Err(VmError::Script {
                function: what.to_string(),
                message: format!(
                    "SkillType: expected a byte, found {}",
                    other.kind_name()
                ),
            });
        }
    };
    let t = skill_type_of_byte(b).ok_or_else(|| VmError::Script {
        function: what.to_string(),
        message: format!("SkillType {b} is outside ESkillType"),
    })?;
    Ok((b, t))
}

fn has_trained_of_type_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = this_tree(c, HAS_TRAINED_OF_TYPE)?;
    require_resident_tree(c.vm, this, HAS_TRAINED_OF_TYPE)?;
    let (b, t) = parse_skill_type_arg(c, HAS_TRAINED_OF_TYPE)?;
    let reflected_non_empty = validate_tree_query_layout(c.vm, this, Some(b), HAS_TRAINED_OF_TYPE)?;
    let trees = install(c.vm)?;
    let trees = trees
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
    match trees.get(this) {
        Some(tree) => Ok(Value::Bool(tree.has_trained_of_type(t)?)),
        None if reflected_non_empty => Err(NotYet::not_read(
            "HasTrainedASkillOfType: reflected Skills is populated on an uninitialized PlayerSkillTree",
            RECORD_UNINIT,
        )
        .into()),
        None => Ok(Value::Bool(false)),
    }
}

fn all_skills_of_type_iter(c: &mut NativeCall<'_>) -> Result<IteratorResult, VmError> {
    let this = this_tree(c, ALL_SKILLS_OF_TYPE)?;
    require_resident_tree(c.vm, this, ALL_SKILLS_OF_TYPE)?;
    let (b, t) = parse_skill_type_arg(c, ALL_SKILLS_OF_TYPE)?;
    let reflected_non_empty = validate_tree_query_layout(c.vm, this, Some(b), ALL_SKILLS_OF_TYPE)?;
    c.check_out(1, &Value::Object(None))?;
    let trees = install(c.vm)?;
    let items: Vec<Value> = {
        let trees = trees
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
        match trees.get(this) {
            Some(tree) => tree
                .skills_of_type(t)?
                .into_iter()
                .map(|d| Value::Object(Some(d)))
                .collect(),
            None if reflected_non_empty => {
                return Err(NotYet::not_read(
                    "AllSkillsOfType: reflected Skills is populated on an uninitialized PlayerSkillTree",
                    RECORD_UNINIT,
                )
                .into());
            }
            None => Vec::new(),
        }
    };
    for v in &items {
        c.check_out(1, v)?;
    }
    Ok(IteratorResult::new(1, items))
}

fn all_skills_iter(c: &mut NativeCall<'_>) -> Result<IteratorResult, VmError> {
    let this = this_tree(c, ALL_SKILLS)?;
    require_resident_tree(c.vm, this, ALL_SKILLS)?;
    let reflected_non_empty = validate_tree_query_layout(c.vm, this, None, ALL_SKILLS)?;
    c.check_out(0, &Value::Object(None))?;
    let trees = install(c.vm)?;
    let items: Vec<Value> = {
        let trees = trees
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
        match trees.get(this) {
            Some(tree) => {
                if !tree.proficiencies_read {
                    return Err(no_proficiencies("AllSkills").into());
                }
                tree.skills
                    .iter()
                    .map(|s| Value::Object(Some(s.definition)))
                    .collect()
            }
            None if reflected_non_empty => {
                return Err(NotYet::not_read(
                    "AllSkills: reflected Skills is populated on an uninitialized PlayerSkillTree",
                    RECORD_UNINIT,
                )
                .into());
            }
            None => Vec::new(),
        }
    };
    for v in &items {
        c.check_out(0, v)?;
    }
    Ok(IteratorResult::new(0, items))
}

/// `WillowGame.PlayerSkillTree.GetActionSkill()` in `ParityMode::Off` (`NATIVE_ADD_HIT_LOCATION.md` §3.1; UNVERIFIED):
/// - If `this` is initialized in [`Trees`], returns `tree.action_skill`.
/// - If `this` is uninitialized (not in [`Trees`]): validates resident receiver and declared reflected `Skills` /
///   `FirstSkillTypeIndex` layout, reads `idx = FirstSkillTypeIndex[1]` (`SKILL_TYPE_Action`), bounds-checks
///   `0 <= idx < Skills.len()`, and returns `Skills[idx].Definition` (or `None` when `Skills` is empty or `idx` is
///   out of bounds). Zero writes, zero loads.
fn get_action_skill_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = this_tree(c, GET_ACTION_SKILL)?;
    require_resident_tree(c.vm, this, GET_ACTION_SKILL)?;
    let reflected_non_empty = validate_tree_query_layout(c.vm, this, Some(1), GET_ACTION_SKILL)?;
    let trees = install(c.vm)?;
    let trees = trees
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
    if let Some(tree) = trees.get(this) {
        return Ok(Value::Object(tree.action_skill));
    }
    if !reflected_non_empty {
        return Ok(Value::Object(None));
    }
    let class = c.vm.space.heap.get(this)?.class;
    let Some(p_idx) = c.vm.space.prop(class, "FirstSkillTypeIndex") else {
        return Err(NotYet::not_read(
            "GetActionSkill: reflected Skills is populated on an uninitialized PlayerSkillTree without FirstSkillTypeIndex",
            RECORD_UNINIT,
        )
        .into());
    };
    let idx = match c.vm.space.read(this, PropAddr::element(p_idx, 1))? {
        Value::Int(i) => *i,
        other => {
            return Err(VmError::Script {
                function: GET_ACTION_SKILL.to_string(),
                message: format!(
                    "FirstSkillTypeIndex[1] holds {}, not an int",
                    other.kind_name()
                ),
            });
        }
    };
    let Ok(idx) = usize::try_from(idx) else {
        return Ok(Value::Object(None));
    };
    let Some(p_skills) = c.vm.space.prop(class, "Skills") else {
        return Ok(Value::Object(None));
    };
    let Some(skills_decl) = c.vm.space.classes.decl(p_skills) else {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: "Skills has no declaration".to_string(),
        });
    };
    let PropKind::Array(elem_kind) = &skills_decl.kind else {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: "Skills is not declared as a dynamic array".to_string(),
        });
    };
    let PropKind::Struct(elem_sid) = **elem_kind else {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: "Skills is not declared as an array of structs".to_string(),
        });
    };
    let elem_layout = c
        .vm
        .space
        .classes
        .struct_layout(elem_sid)
        .ok_or_else(|| VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: "Skills element struct has no layout".to_string(),
        })?;
    let (def_idx, def_decl) = c
        .vm
        .space
        .names
        .find("Definition")
        .and_then(|n| elem_layout.field(n))
        .ok_or_else(|| VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!(
                "struct {} has no field Definition",
                elem_layout.path().as_str()
            ),
        })?;
    if def_decl.array_dim != 1 {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!(
                "Skills element Definition has array_dim {}, expected 1",
                def_decl.array_dim
            ),
        });
    }
    if !matches!(def_decl.kind, PropKind::Object { .. }) {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!(
                "Skills element Definition is declared as {:?}, expected an object",
                def_decl.kind
            ),
        });
    }
    let Value::Array(items) = c.vm.space.read(this, PropAddr::scalar(p_skills))? else {
        return Ok(Value::Object(None));
    };
    let Some(entry) = items.get(idx) else {
        return Ok(Value::Object(None));
    };
    let Value::Struct(sv) = entry else {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!("Skills[{idx}] holds {}, not a struct", entry.kind_name()),
        });
    };
    if sv.ty != elem_sid {
        return Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!("Skills[{idx}] has wrong struct type"),
        });
    }
    let def_val = sv.fields.get(def_idx as usize).ok_or_else(|| VmError::Script {
        function: GET_ACTION_SKILL.to_string(),
        message: format!("Skills[{idx}] missing Definition field"),
    })?;
    match def_val {
        Value::Object(o) => Ok(Value::Object(*o)),
        Value::None => Ok(Value::Object(None)),
        other => Err(VmError::Script {
            function: GET_ACTION_SKILL.to_string(),
            message: format!(
                "Skills[{idx}].Definition holds {}, not an object",
                other.kind_name()
            ),
        }),
    }
}

/// Per-function bound flags for [`register_query_natives`]: each entry is marked ONLY after its target function or
/// iterator is actually bound on the VM, so calling `init::Pack` before `WillowGame.PlayerSkillTree` functions are
/// declared never permanently skips later declarations, while repeated calls incur zero duplicate-iterator errors and
/// zero `native_shadows()`.
#[derive(Default)]
struct TreeQueryBound {
    all_skills_of_type_canonical: bool,
    all_skills_of_type: bool,
    all_skills_canonical: bool,
    all_skills: bool,
    get_action_skill: bool,
}

fn tree_query_bound(vm: &mut Vm) -> Result<Rc<RefCell<TreeQueryBound>>, VmError> {
    match vm.service::<TreeQueryBound>() {
        Some(s) => Ok(s),
        None => vm.add_service(TreeQueryBound::default()),
    }
}

/// Resolves `path` in `WillowGame` without masking real package load/corruption errors (matching
/// `ow-combat/src/dialog_templates.rs`):
/// - empty package root: `find_function_if_any(path)?`;
/// - non-empty root: check `store.load("WillowGame")` first — if `PackageNotFound`, still find manually declared
///   in-memory functions and cleanly return `Ok(None)` when absent; if present, `find_function_if_any(path)?`; any
///   other `StoreError` (e.g. corrupt package) propagates verbatim.
fn find_willow_function_if_any(vm: &mut Vm, path: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if vm.defs.packages().root().as_os_str().is_empty() {
        return vm.find_function_if_any(path);
    }
    let pkg = ow_core::PackageName::parse("WillowGame").map_err(|e| VmError::Script {
        function: path.to_string(),
        message: format!("invalid package name: {e}"),
    })?;
    let pkg_present = {
        let (_, store) = vm.defs.code_mut();
        match store.load(&pkg) {
            Ok(_) => true,
            Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
            Err(e) => {
                return Err(VmError::Script {
                    function: path.to_string(),
                    message: format!("{e}"),
                });
            }
        }
    };
    if pkg_present {
        vm.find_function_if_any(path)
    } else {
        match vm.find_function_if_any(path) {
            Ok(found) => Ok(found),
            Err(_) => Ok(None),
        }
    }
}

/// Binds `PlayerSkillTree.AllSkillsOfType`, `PlayerSkillTree.AllSkills`, `PlayerSkillTree.HasTrainedASkillOfType`,
/// and `PlayerSkillTree.GetActionSkill` in `ParityMode::Off` only (`ParityMode::Reference` binds nothing). Idempotent
/// across [`Pack`] and [`init::Pack`], deferring per-entry bound markers until each declaration is actually bound.
pub fn register_query_natives(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    install(vm)?;
    let state = tree_query_bound(vm)?;
    let (bound_of_type_canon, bound_of_type, bound_all_canon, bound_all, bound_action) = {
        let g = state
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?;
        (
            g.all_skills_of_type_canonical,
            g.all_skills_of_type,
            g.all_skills_canonical,
            g.all_skills,
            g.get_action_skill,
        )
    };
    if !bound_of_type_canon {
        vm.register_iterator(ALL_SKILLS_OF_TYPE_KEY, Rc::new(all_skills_of_type_iter))?;
        state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?
            .all_skills_of_type_canonical = true;
    }
    if !bound_of_type
        && let Some(id) = find_willow_function_if_any(vm, ALL_SKILLS_OF_TYPE)?
        && let Some(key) = vm.function(id).and_then(|d| d.native_key.clone())
    {
        if key != ALL_SKILLS_OF_TYPE_KEY {
            vm.register_iterator(&key, Rc::new(all_skills_of_type_iter))?;
        }
        state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?
            .all_skills_of_type = true;
    }
    if !bound_all_canon {
        vm.register_iterator(ALL_SKILLS_KEY, Rc::new(all_skills_iter))?;
        state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?
            .all_skills_canonical = true;
    }
    if !bound_all
        && let Some(id) = find_willow_function_if_any(vm, ALL_SKILLS)?
        && let Some(key) = vm.function(id).and_then(|d| d.native_key.clone())
    {
        if key != ALL_SKILLS_KEY {
            vm.register_iterator(&key, Rc::new(all_skills_iter))?;
        }
        state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?
            .all_skills = true;
    }
    register_has_trained_a_skill_of_type(vm)?;
    if !bound_action {
        bind(vm, GET_ACTION_SKILL, Rc::new(get_action_skill_native))?;
        if let Ok(id) = vm.find_function(GET_ACTION_SKILL)
            && vm.is_bound_unaudited(id)
        {
            state
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeQueryBound"))?
                .get_action_skill = true;
        }
    }
    Ok(())
}

/// Back-compat alias for [`register_query_natives`] (PR #881 r1 finding 6 unified with #889).
pub fn register_all_skills_of_type(vm: &mut Vm) -> Result<(), VmError> {
    register_query_natives(vm)
}

/// The tree natives as a [`NativePack`]: `Initialize` builds the [`SkillTree`] of the object (a second call is a
/// no-op, as the record says) marked as built without the globals' proficiencies (the field is not named in the
/// record), so every answer about a proficiency is `NotYet`; the others read or change it. Not bound:
/// `GetSkillState`, `GetBranchState` and `GetTierState`, whose out structs this crate does not write yet (Open; the
/// installed `ServerUpgradeSkill` calls `GetSkillState`, so a spend through the script stops there).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        install(vm)?;
        register_player_skill_query(vm)?;
        register_current_proficiency_skill_query(vm)?;
        let [_init, upgrade, set, spent, action, _trained] = NATIVE_PATHS;
        register_initialize(vm)?;
        register_query_natives(vm)?;
        bind(
            vm,
            upgrade,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let skill = obj_arg(c, 0)?;
                with_tree(c, upgrade, |cx, t| {
                    Ok(Value::Bool(match skill {
                        Some(s) => t.upgrade(cx, s)?,
                        None => false,
                    }))
                })
            }),
        )?;
        bind(
            vm,
            set,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let skill = obj_arg(c, 0)?;
                let grade = match c.arg(1)? {
                    Value::Int(i) => *i,
                    other => {
                        return Err(VmError::Script {
                            function: set.to_string(),
                            message: format!(
                                "SkillGrade: expected an int, found {}",
                                other.kind_name()
                            ),
                        });
                    }
                };
                with_tree(c, set, |cx, t| {
                    Ok(Value::Bool(match skill {
                        Some(s) => t.set_grade(cx, s, grade)?,
                        None => false,
                    }))
                })
            }),
        )?;
        bind(
            vm,
            spent,
            Rc::new(move |c: &mut NativeCall<'_>| {
                with_tree(c, spent, |_, t| Ok(Value::Int(t.points_spent()?)))
            }),
        )?;
        if vm.parity != ParityMode::Off {
            bind(
                vm,
                action,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    with_tree(c, action, |_, t| Ok(Value::Object(t.action_skill)))
                }),
            )?;
            register_has_trained_a_skill_of_type(vm)?;
        }
        Ok(())
    }
}

/// The answer to `EngineQuery::PlayerSkill` (`PlayerSkillAttributeValueResolver`), registered on a world's query
/// service when there is one: `NotYet { NotPorted }` naming the contract gap. The resolver (`ow-attr`) reads `Grade`
/// on the object the query returns, but the record's value is the grade **in the tree** (NATIVE_ATTRIBUTES.md section
/// 6), which is the tree's own memory ([`SkillTree::grade`]), not an object property. The active `Skill` object's
/// `Grade` is `max(grade, 1)` and exists only while the skill runs, so returning it would answer 0 for a trained skill
/// that is not active (an action skill between casts) and 1 for nothing at grade 0: a guessed value, refused here.
/// Contract item for the hub: a grade-valued query (decision 2026-11-16-42).
pub fn register_player_skill_query(vm: &mut Vm) -> Result<(), VmError> {
    use ow_world::query::{QueryFn, QueryKind, WorldQuery};
    let Some(q) = vm.service::<WorldQuery>() else {
        return Ok(());
    };
    let mut q = q
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_world::query::WorldQuery"))?;
    if q.has_handler(QueryKind::PlayerSkill) {
        return Ok(());
    }
    let handler: QueryFn = Rc::new(|query, source, _w| {
        Err(NotYet::not_ported(
            format!("{query:?} from {source:?}: the tree's grade is not an object the resolver can read (contract item, decision 2026-11-16-42)"),
            RECORD,
        )
        .into())
    });
    q.register(QueryKind::PlayerSkill, handler)
}

/// Registers the `EngineQuery::CurrentProficiencySkillDefinition` handler on the VM's [`WorldQuery`] service (when
/// present), backed by [`Trees`] and [`SkillTree::current_proficiency_skill`] (`#848` section 3.4, decision
/// `2026-12-04-31`, **UNVERIFIED** in the running game). Read-only, load-free:
/// - returns `Ok(Some(def))` for the first trained `SKILL_TYPE_Proficiency` skill in `source`'s tree;
/// - returns `Ok(None)` when `source`'s tree has proficiencies loaded and none is trained (`grade == 0`);
/// - refuses with `NotYet { NotRead }` when `source` was never initialized in [`Trees`] or was initialized without
///   proficiency definitions (`proficiencies_read == false`).
pub fn register_current_proficiency_skill_query(vm: &mut Vm) -> Result<(), VmError> {
    use ow_attr::api::{AttrError, EngineQuery};
    use ow_world::query::{QueryFn, QueryKind, ReadOnlyQueryFn, WorldQuery};
    let Some(q) = vm.service::<WorldQuery>() else {
        return Ok(());
    };
    let trees = install(vm)?;
    let mut q = q
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_world::query::WorldQuery"))?;
    if q.has_handler(QueryKind::CurrentProficiencySkillDefinition) {
        return Ok(());
    }
    let query_trees = |trees: &RefCell<Trees>, query: EngineQuery, source: ObjRef| -> Result<Option<ObjRef>, AttrError> {
        if !matches!(query, EngineQuery::CurrentProficiencySkillDefinition) {
            return Err(AttrError::World(format!(
                "CurrentProficiencySkillDefinition handler received unexpected query {query:?}"
            )));
        }
        let trees = trees.try_borrow().map_err(|_| {
            AttrError::World("CurrentProficiencySkillDefinition: ow_skills::tree::Trees is borrowed".into())
        })?;
        let Some(tree) = trees.get(source) else {
            return Err(NotYet::not_read(
                "CurrentProficiencySkillDefinition on a PlayerSkillTree that was never initialized",
                RECORD,
            )
            .into());
        };
        match tree.current_proficiency_skill() {
            Ok(opt) => Ok(opt),
            Err(SkillError::NotYet(n)) => Err(AttrError::NotYet(n)),
            Err(other) => Err(AttrError::World(other.to_string())),
        }
    };
    let trees_ro = trees.clone();
    let handler: QueryFn = Rc::new(move |query, source, _w| query_trees(&trees, query, source));
    let ro_handler: ReadOnlyQueryFn =
        Rc::new(move |query, source, _space, _defs| query_trees(&trees_ro, query, source));
    q.register_with_read_only(QueryKind::CurrentProficiencySkillDefinition, handler, ro_handler)
}

/// Every entry of the static-array field `name` of the struct value `v` (a static-array field takes `array_dim`
/// consecutive entries of the struct's value).
pub(crate) fn static_field<'v>(
    space: &ow_object::heap::ObjectSpace,
    v: &'v Value,
    name: &str,
) -> Result<&'v [Value], SkillError> {
    let s = v
        .as_struct()
        .ok_or_else(|| SkillError::bad(format!("expected a struct with field {name}")))?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| SkillError::bad("a struct without a layout"))?;
    let (entry, decl) = space
        .names
        .find(name)
        .and_then(|n| layout.field(n))
        .ok_or_else(|| {
            SkillError::bad(format!(
                "struct {} has no field {name}",
                layout.path().as_str()
            ))
        })?;
    let start =
        usize::try_from(entry).map_err(|_| SkillError::bad("a field entry out of range"))?;
    let dim = usize::try_from(decl.array_dim)
        .map_err(|_| SkillError::bad("an array size out of range"))?;
    let end = start
        .checked_add(dim)
        .ok_or_else(|| SkillError::bad("an array size out of range"))?;
    s.fields.get(start..end).ok_or_else(|| {
        SkillError::bad(format!(
            "struct {} value lacks field {name}",
            layout.path().as_str()
        ))
    })
}

#[cfg(test)]
mod tests;
