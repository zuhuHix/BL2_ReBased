//! Owner: lane STORY-A3. Opening-campaign story NPC, early-game enemy, and early-game boss
//! `SkeletalMesh`, diffuse `Texture2D`, and `AnimSequence` clip loader for Borderlands 2's
//! early campaign (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P` and their streaming
//! sublevels).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Reuse & Clean-Room Status:** All binary decoding reuses the existing `ow-assets` readers
//! ([`crate::skeletal_lods::lod0_to_skeletal_mesh`], [`crate::skeletal_lods::bind_sequence_by_bone_name`],
//! [`crate::anim_seq::load_anim_set`], and [`crate::texture::read_texture`]) with zero duplicated
//! decoders and zero third-party crates. Package names, `SkeletalMesh` export paths,
//! `MaterialInstanceConstant` paths, `AnimSet` paths, `SkeletalMeshComponent.Scale`, and
//! `CylinderComponent.CollisionHeight` values were observed read-only from installed cooked
//! packages; animation role classification, diffuse material slot ranking, and cross-package
//! resolution heuristics remain **UNVERIFIED** in the running game.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ow_core::{DetMap, DetSet, install};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::anim_seq::load_anim_set;
use crate::animation::{AnimSequence, AnimSet, BoundClip};
use crate::mesh::read_mesh;
use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh, conjugate};
use crate::skeletal_lods::{
    NativeSkeletalMesh, SKELETAL_MESH_PROPERTY_OFFSET, bind_sequence_by_bone_name,
    lod0_to_skeletal_mesh,
};
use crate::texture::read_texture;

/// Maximum `MaterialInstanceConstant.Parent` hops followed when resolving diffuse textures
/// (guards against cyclic parent chains; host heuristic, **UNVERIFIED**).
const MAX_MATERIAL_PARENT_DEPTH: usize = 16;

/// Maximum worker threads used when loading multiple deduplicated map `.upk` packages in parallel
/// (matches `crate::scene::MAX_SCENE_WORKERS`; host heuristic, **UNVERIFIED**).
const MAX_CAST_LOAD_WORKERS: usize = 4;

/// Sublevel suffixes skipped during map-wide story-cast package discovery because they contain
/// audio, lighting, skyboxes, particles, or physics proxies rather than character meshes/clips
/// (host heuristic, **UNVERIFIED**).
const SKIPPED_SUBLEVEL_SUFFIXES: [&str; 5] = ["_audio", "_light", "_skybox", "_fx", "_px"];

/// Opening-campaign story NPC, Sanctuary cast, early-game enemy, and early-game boss archetypes
/// covering *My First Gun* -> *Cleaning Up the Berg* -> *Best Minion Ever* -> *The Road to
/// Sanctuary* -> full Sanctuary town cast.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryActorArchetype {
    // Story NPCs
    Claptrap,
    SirHammerlock,
    Marcus,
    Scooter,
    // Early-Game Enemies
    BullymongMonglet,
    BullymongAdult,
    BanditPsycho,
    BanditMarauder,
    SkagPup,
    // Early-Game Bosses
    BossKnuckleDragger,
    BossBoom,
    BossBewm,
    BossCaptainFlynt,
    // Sanctuary Named Story NPCs (Wave 2 Lane S2-5)
    Moxxi,
    Roland,
    Lilith,
    DrZed,
    Tannis,
    CrazyEarl,
    // Sanctuary Firing Range Target Dummy
    TargetDummy,
    // Sanctuary Ambient Citizens & Resistance Patrols
    CitizenMale,
    CitizenFemale,
    ResistanceFighter,
    // First-Hour Extended Cast & Archetypes (Wave 2 w2-story-cast-bosses)
    CorporalReiss,
    BanditBruiser,
    BanditMidget,
    BigBertha,
}

/// Ordered package, `SkeletalMesh`, `MaterialInstanceConstant`, and `AnimSet` search hints for a
/// [`StoryActorArchetype`]. All names are matched ASCII case-insensitively so both Windows
/// mixed-case and Aspyr Linux lowercase installs resolve identically.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoryActorSearchHints {
    /// Ordered candidate `.upk` filenames under `CookedPCConsole`.
    pub packages: &'static [&'static str],
    /// Ordered candidate `SkeletalMesh` export paths or leaf names.
    pub mesh_exports: &'static [&'static str],
    /// Ordered archetype-specific `MaterialInstanceConstant` paths checked before default mesh slots.
    pub material_overrides: &'static [&'static str],
    /// Ordered candidate `AnimSet` export paths or leaf names.
    pub anim_sets: &'static [&'static str],
}

impl StoryActorArchetype {
    /// All 27 campaign story, Sanctuary cast, enemy, turret, and boss archetypes in deterministic
    /// canonical order.
    pub const ALL: &'static [StoryActorArchetype] = &[
        StoryActorArchetype::Claptrap,
        StoryActorArchetype::SirHammerlock,
        StoryActorArchetype::Marcus,
        StoryActorArchetype::Scooter,
        StoryActorArchetype::BullymongMonglet,
        StoryActorArchetype::BullymongAdult,
        StoryActorArchetype::BanditPsycho,
        StoryActorArchetype::BanditMarauder,
        StoryActorArchetype::SkagPup,
        StoryActorArchetype::BossKnuckleDragger,
        StoryActorArchetype::BossBoom,
        StoryActorArchetype::BossBewm,
        StoryActorArchetype::BossCaptainFlynt,
        StoryActorArchetype::Moxxi,
        StoryActorArchetype::Roland,
        StoryActorArchetype::Lilith,
        StoryActorArchetype::DrZed,
        StoryActorArchetype::Tannis,
        StoryActorArchetype::CrazyEarl,
        StoryActorArchetype::TargetDummy,
        StoryActorArchetype::CitizenMale,
        StoryActorArchetype::CitizenFemale,
        StoryActorArchetype::ResistanceFighter,
        StoryActorArchetype::CorporalReiss,
        StoryActorArchetype::BanditBruiser,
        StoryActorArchetype::BanditMidget,
        StoryActorArchetype::BigBertha,
    ];

    /// Human-readable display name for UI, debug overlays, and reports.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Claptrap => "Claptrap",
            Self::SirHammerlock => "Sir Hammerlock",
            Self::Marcus => "Marcus",
            Self::Scooter => "Scooter",
            Self::BullymongMonglet => "Bullymong Monglet",
            Self::BullymongAdult => "Bullymong",
            Self::BanditPsycho => "Bandit Psycho",
            Self::BanditMarauder => "Bandit Marauder",
            Self::SkagPup => "Skag Pup",
            Self::BossKnuckleDragger => "Knuckle Dragger",
            Self::BossBoom => "Boom",
            Self::BossBewm => "Bewm",
            Self::BossCaptainFlynt => "Captain Flynt",
            Self::Moxxi => "Moxxi",
            Self::Roland => "Roland",
            Self::Lilith => "Lilith",
            Self::DrZed => "Dr. Zed",
            Self::Tannis => "Tannis",
            Self::CrazyEarl => "Crazy Earl",
            Self::TargetDummy => "Target Dummy",
            Self::CitizenMale => "Sanctuary Citizen (Male)",
            Self::CitizenFemale => "Sanctuary Citizen (Female)",
            Self::ResistanceFighter => "Resistance Fighter",
            Self::CorporalReiss => "Corporal Reiss",
            Self::BanditBruiser => "Bandit Bruiser",
            Self::BanditMidget => "Bandit Midget",
            Self::BigBertha => "Big Bertha",
        }
    }

    /// Returns `true` for opening-campaign boss encounters (`Knuckle Dragger`, `Boom`, `Bewm`,
    /// and `Captain Flynt`).
    pub const fn is_boss(self) -> bool {
        matches!(
            self,
            Self::BossKnuckleDragger | Self::BossBoom | Self::BossBewm | Self::BossCaptainFlynt
        )
    }

    /// Returns `true` for friendly story NPCs and Sanctuary citizens / Resistance fighters
    /// (excludes `TargetDummy`, enemies, and bosses so firing-range targets remain shootable).
    pub const fn is_friendly_npc(self) -> bool {
        matches!(
            self,
            Self::Claptrap
                | Self::SirHammerlock
                | Self::Marcus
                | Self::Scooter
                | Self::Moxxi
                | Self::Roland
                | Self::Lilith
                | Self::DrZed
                | Self::Tannis
                | Self::CrazyEarl
                | Self::CitizenMale
                | Self::CitizenFemale
                | Self::ResistanceFighter
                | Self::CorporalReiss
        )
    }

    /// Returns `true` for ambient town crowd / patrol archetypes (`CitizenMale`, `CitizenFemale`,
    /// and `ResistanceFighter`) that yield draw-slot priority to named NPCs and quest/combat
    /// targets under distance culling (**UNVERIFIED** host classification).
    pub const fn is_ambient_npc(self) -> bool {
        matches!(
            self,
            Self::CitizenMale | Self::CitizenFemale | Self::ResistanceFighter
        )
    }

    /// Returns `true` for named story NPCs (`Claptrap`, `SirHammerlock`, `Marcus`, `Scooter`,
    /// `Moxxi`, `Roland`, `Lilith`, `DrZed`, `Tannis`, and `CrazyEarl`).
    pub const fn is_named_story_npc(self) -> bool {
        self.is_friendly_npc() && !self.is_ambient_npc()
    }

    /// Default skeletal mesh uniform draw scale observed on each archetype's cooked
    /// `SkeletalMeshComponent.Scale` property (**UNVERIFIED** in the running game; defaults to
    /// `1.0` where omitted on the cooked archetype).
    pub const fn default_scale(self) -> f32 {
        match self {
            Self::Claptrap => 1.0,
            Self::SirHammerlock => 1.0,
            Self::Marcus => 1.0,
            Self::Scooter => 1.0,
            // Pawn_PrimalBeastBaby.SkeletalMeshComponent_986: Scale = 0.5
            Self::BullymongMonglet => 0.5,
            // Pawn_PrimalBeastAdult.SkeletalMeshComponent_978: default 1.0
            Self::BullymongAdult => 1.0,
            Self::BanditPsycho => 1.0,
            Self::BanditMarauder => 1.0,
            // Pawn_SkagPup.SkeletalMeshComponent_45: Scale = 0.75
            Self::SkagPup => 0.75,
            // Pawn_PrimalBeast_KnuckleDragger.SkeletalMeshComponent_183: default 1.0
            Self::BossKnuckleDragger => 1.0,
            // Pawn_Boom.SkeletalMeshComponent_564: Scale = 0.6 (midget marauder)
            Self::BossBoom => 0.6,
            // Pawn_BoomBoom.SkeletalMeshComponent_0: default 1.0
            Self::BossBewm => 1.0,
            // Pawn_Flynt.SkeletalMeshComponent_0: Scale = 1.5
            Self::BossCaptainFlynt => 1.5,
            // Sanctuary_Dynamic.upk / Sanctuary_Combat.upk cooked SkeletalMeshComponent.Scale
            Self::Moxxi => 1.0,
            Self::Roland => 1.0,
            Self::Lilith => 1.0,
            Self::DrZed => 1.0,
            Self::Tannis => 1.0,
            // InteractiveObj_CrazyEarl_BlackMarket.SkeletalMeshComponent_196: Scale = 0.5
            Self::CrazyEarl => 0.5,
            Self::TargetDummy => 1.0,
            Self::CitizenMale => 1.0,
            Self::CitizenFemale => 1.0,
            Self::ResistanceFighter => 1.0,
            // Corporal Reiss (Ice_Dynamic.upk Pawn_RolandSoldier; UNVERIFIED scale).
            Self::CorporalReiss => 1.0,
            // Bandit Bruiser (UNVERIFIED scale).
            Self::BanditBruiser => 1.15,
            // Bandit Midget (matches Pawn_Boom midget marauder scale 0.6; UNVERIFIED).
            Self::BanditMidget => 0.6,
            // Big Bertha cannon turret (SouthernShelf_Dynamic.upk Pawn_CannonTurret; UNVERIFIED).
            Self::BigBertha => 1.0,
        }
    }

    /// Full collision capsule height in Unreal Units (`2.0 * CylinderComponent.CollisionHeight`
    /// observed on each archetype's cooked `WillowAIPawn` cylinder; **UNVERIFIED** in the running
    /// game).
    pub const fn capsule_height_uu(self) -> f32 {
        match self {
            Self::Claptrap => 100.0,
            Self::SirHammerlock => 160.0,
            Self::Marcus => 160.0,
            Self::Scooter => 160.0,
            Self::BullymongMonglet => 96.0,
            Self::BullymongAdult => 180.0,
            Self::BanditPsycho => 160.0,
            Self::BanditMarauder => 176.0,
            Self::SkagPup => 80.0,
            Self::BossKnuckleDragger => 180.0,
            Self::BossBoom => 140.0,
            Self::BossBewm => 160.0,
            Self::BossCaptainFlynt => 190.0,
            Self::Moxxi => 160.0,
            Self::Roland => 160.0,
            Self::Lilith => 160.0,
            Self::DrZed => 160.0,
            Self::Tannis => 160.0,
            // InteractiveObject door-slot bust (no WillowAIPawn CylinderComponent; UNVERIFIED).
            Self::CrazyEarl => 120.0,
            Self::TargetDummy => 160.0,
            Self::CitizenMale => 160.0,
            Self::CitizenFemale => 160.0,
            Self::ResistanceFighter => 160.0,
            Self::CorporalReiss => 160.0,
            Self::BanditBruiser => 190.0,
            Self::BanditMidget => 110.0,
            Self::BigBertha => 140.0,
        }
    }

    /// Ordered package, `SkeletalMesh`, material override, and `AnimSet` hints confirmed from
    /// installed Borderlands 2 cooked packages (`Glacial`, `SouthernShelf`, `Ice`, `Sanctuary`).
    pub const fn mesh_search_hints(self) -> StoryActorSearchHints {
        match self {
            Self::Claptrap => StoryActorSearchHints {
                packages: &[
                    "Glacial_Dynamic.upk",
                    "Glacial_P.upk",
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                ],
                mesh_exports: &["Char_ClapTrap.Meshes.Skel_ClapTrap", "Skel_ClapTrap"],
                material_overrides: &["Char_ClapTrap.Materials.Mati_ClapTrapBody"],
                anim_sets: &[
                    "Anim_Claptrap.Anim_Claptrap",
                    "Anim_Claptrap.Anim_Opening_Sequence_V3",
                    "Anim_Glacial.Anim_Glacial_Claptrap",
                    "Anim_IntroShared.Anim_IntroShared_Claptrap",
                    "Anim_SouthernShelf.Anim_Claptrap",
                    "Anim_Sanctuary.Anim_Claptrap",
                ],
            },
            Self::SirHammerlock => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                ],
                mesh_exports: &[
                    "Char_SirHammerlock.Mesh.Skel_SirHammerlock",
                    "Skel_SirHammerlock",
                ],
                material_overrides: &[
                    "Char_SirHammerlock.Materials.Mati_SirHammerlock_Body",
                    "Char_SirHammerlock.Materials.Mati_SirHammerlock_Head",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                    "Anim_Sanctuary.Anim_SirHammerlock",
                    "Anim_SouthernShelf.Anim_Hammerlock",
                ],
            },
            Self::Marcus => StoryActorSearchHints {
                packages: &["Sanctuary_Dynamic.upk", "Sanctuary_P.upk"],
                mesh_exports: &["Char_Marcus.Meshes.Skel_Marcus", "Skel_Marcus"],
                material_overrides: &[
                    "Char_Marcus.Materials.Mati_Marcus_Body",
                    "Char_Marcus.Materials.Mati_Marcus_Head",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::Scooter => StoryActorSearchHints {
                packages: &["Sanctuary_Dynamic.upk", "Sanctuary_P.upk"],
                mesh_exports: &["Char_Scooter.Meshes.Skel_Scooter", "Skel_Scooter"],
                material_overrides: &[
                    "Char_Scooter.Materials.Mati_ScooterBody",
                    "Char_Scooter.Materials.Mati_ScooterHead",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                    "Anim_Sanctuary.Anim_FuelInjector_Scooter",
                ],
            },
            Self::BullymongMonglet => StoryActorSearchHints {
                packages: &[
                    "Glacial_Dynamic.upk",
                    "Glacial_P.upk",
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &["Char_PrimalBeast.Mesh.Skel_PrimalBeast", "Skel_PrimalBeast"],
                material_overrides: &[
                    "Char_PrimalBeast.Materials.Mati_Monglet",
                    "Char_PrimalBeast.Materials.Mati_PrimalBeast",
                ],
                anim_sets: &["Anim_PrimalBeast.Unarmed"],
            },
            Self::BullymongAdult => StoryActorSearchHints {
                packages: &[
                    "Glacial_Dynamic.upk",
                    "Glacial_P.upk",
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &["Char_PrimalBeast.Mesh.Skel_PrimalBeast", "Skel_PrimalBeast"],
                material_overrides: &[
                    "Char_PrimalBeast.Materials.Mati_BullymongAdult",
                    "Char_PrimalBeast.Materials.Mati_Bullymong",
                    "Char_PrimalBeast.Materials.Mati_PrimalBeast",
                ],
                anim_sets: &["Anim_PrimalBeast.Unarmed"],
            },
            Self::BanditPsycho => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "SouthernShelf_Freighter.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &[
                    "Char_Bandit_Psycho.Mesh.Skel_BanditPsycho",
                    "Skel_BanditPsycho",
                ],
                material_overrides: &["Char_Bandit_Psycho.Materials.Mati_PsychoStandard"],
                anim_sets: &["Anim_Psycho.Base_Pyscho", "Anim_Bandits.Base_Bandits"],
            },
            Self::BanditMarauder => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "SouthernShelf_Freighter.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &[
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                ],
                material_overrides: &["Char_Bandit_Marauder.Materials.Mati_BanditMarauder"],
                anim_sets: &[
                    "Anim_Bandits.Base_Bandits",
                    "Anim_Bandits.Rifle_Bandits",
                    "Anim_Bandits.Pistol_Bandits",
                ],
            },
            Self::SkagPup => StoryActorSearchHints {
                packages: &["Ice_Dynamic.upk", "Ice_P.upk"],
                mesh_exports: &["Char_Skag.Mesh.Skel_Skag", "Skel_Skag"],
                material_overrides: &[
                    "Char_Skag.Materials.Mati_Skag_Pup",
                    "Char_Skag.Materials.Mati_Skag_Adult",
                ],
                anim_sets: &["Anim_Skag.Skag_Shared"],
            },
            Self::BossKnuckleDragger => StoryActorSearchHints {
                packages: &["Glacial_Dynamic.upk", "Glacial_P.upk"],
                mesh_exports: &["Char_PrimalBeast.Mesh.Skel_PrimalBeast", "Skel_PrimalBeast"],
                material_overrides: &[
                    "Char_PrimalBeast.Materials.Mati_KnuckleDragger",
                    "Char_PrimalBeast.Materials.Mati_PrimalBeast",
                ],
                anim_sets: &["Anim_PrimalBeast.Unarmed", "Anim_Glacial.Anim_Knuckledragger"],
            },
            Self::BossBoom => StoryActorSearchHints {
                packages: &["SouthernShelf_Dynamic.upk", "SouthernShelf_P.upk"],
                mesh_exports: &[
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                ],
                material_overrides: &[
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder_Boom",
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder",
                ],
                anim_sets: &[
                    "Anim_Bandits.Base_Bandits",
                    "Anim_SouthernShelf.Anim_Cannon_Bandit",
                    "Anim_SouthernShelf.Anim_BoomBoom",
                ],
            },
            Self::BossBewm => StoryActorSearchHints {
                packages: &["SouthernShelf_Dynamic.upk", "SouthernShelf_P.upk"],
                mesh_exports: &[
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                ],
                material_overrides: &[
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder_Gettle",
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder",
                ],
                anim_sets: &[
                    "Anim_Bandits.Base_Bandits",
                    "Anim_SouthernShelf.Anim_Cannon_Bandit",
                    "Anim_SouthernShelf.Anim_BoomBoom",
                ],
            },
            Self::BossCaptainFlynt => StoryActorSearchHints {
                packages: &["SouthernShelf_Dynamic.upk", "SouthernShelf_P.upk"],
                mesh_exports: &["Char_Nomad.Mesh.Skel_Nomad", "Skel_Nomad"],
                material_overrides: &[
                    "Char_Nomad.Materials.Mati_NomadFlint",
                    "Char_Nomad.Materials.Mati_NomadRed",
                ],
                anim_sets: &[
                    "Anim_Nomad.Base_Nomad",
                    "Anim_Nomad.Flynt",
                    "Anim_SouthernShelf.Anim_Flynt",
                ],
            },
            Self::Moxxi => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Moxxi.Meshes.Skel_Moxxi", "Skel_Moxxi"],
                material_overrides: &[
                    "Char_Moxxi.Materials.Mati_MoxxiBody_Purple",
                    "Char_Moxxi.Materials.Mati_MoxxiHead_Purple",
                    "Char_Moxxi.Materials.Mati_MoxxiBody",
                    "Char_Moxxi.Materials.Mati_MoxxiHead",
                ],
                anim_sets: &[
                    "Anim_Moxxi.Anim_Moxxi",
                    "Anim_Moxxi.Gestures_Moxxi",
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                ],
            },
            Self::Roland => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Roland.Mesh.Skel_Roland", "Skel_Roland"],
                material_overrides: &[
                    "Char_Roland.Material.Mati_UpdatedRolandBody",
                    "Char_Roland.Material.Mati_UpdatedRolandHead",
                    "Char_Roland.Material.Mati_RolandBody",
                    "Char_Roland.Material.Mati_RolandHead",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::Lilith => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Lilith.Mesh.Skel_Lilith", "Skel_Lilith"],
                material_overrides: &[
                    "Char_Lilith.Materials.Mati_Lilith_Body",
                    "Char_Lilith.Materials.Mati_Lilith_Head",
                ],
                anim_sets: &[
                    "Anim_Lilith.Anim_Lilith",
                    "Anim_Lilith.Gestures",
                    "Anim_Sanctuary.Anim_Lilith",
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                ],
            },
            Self::DrZed => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Zed.Mesh.Skel_Zed", "Skel_Zed"],
                material_overrides: &[
                    "Char_Zed.Materials.Mati_CChar_Zed_Body_Green",
                    "Char_Zed.Materials.Mati_Char_Zed_Head",
                    "Char_Zed.Materials.Mati_CChar_Zed_Body",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::Tannis => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Tannis.Mesh.Skel_Tannis", "Skel_Tannis"],
                material_overrides: &[
                    "Char_Tannis.Materials.Mati_TannisBody",
                    "Char_Tannis.Materials.Mati_TannisHead",
                ],
                anim_sets: &[
                    "Anim_Tannis.Anim_Tannis",
                    "Anim_Tannis.Gestures",
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                ],
            },
            Self::CrazyEarl => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_Crazy_Earl.Mesh.Skel_CrazyEarl", "Skel_CrazyEarl"],
                material_overrides: &["Char_Crazy_Earl.Mati_CrazyEarl"],
                anim_sets: &["Anim_Crazy_Earl.Anim_Crazy_Earl"],
            },
            Self::TargetDummy => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &[
                    "Char_HyperionWorker.Mesh.Skel_HyperionWorker",
                    "Skel_HyperionWorker",
                ],
                material_overrides: &[
                    "Char_HyperionWorker.Materials.Mati_ZedSurgeryPatient",
                    "Char_HyperionWorker.Materials.Mati_HyperionWorker",
                ],
                anim_sets: &["Anim_Sanctuary.Anim_Fink"],
            },
            Self::CitizenMale => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_P.upk",
                    "Sanctuary_Combat.upk",
                    "Sanctuary_Dynamic.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_GenericMale.Mesh.Skel_GenericMale", "Skel_GenericMale"],
                material_overrides: &[
                    "Char_GenericMale.Materials.GenericMaleBody_Mati",
                    "Char_GenericMale.Materials.GenericMaleHead01_Mati",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::CitizenFemale => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_Combat.upk",
                    "Sanctuary_P.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &[
                    "Char_GenericFemale.Mesh.Skel_GenericFemale",
                    "Skel_GenericFemale",
                ],
                material_overrides: &[
                    "Char_GenericFemale.Materials.GenericFemaleBody_Mati",
                    "Char_GenericFemale.Materials.GenericFemaleHead_Mati",
                    "Char_GenericFemale.Materials.GenericFemaleBody_Fat_Mati",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::ResistanceFighter => StoryActorSearchHints {
                packages: &[
                    "Sanctuary_Dynamic.upk",
                    "Sanctuary_P.upk",
                    "Sanctuary_Combat.upk",
                    "SanctuaryAir_Dynamic.upk",
                ],
                mesh_exports: &["Char_GenericMale.Mesh.Skel_GenericMale", "Skel_GenericMale"],
                material_overrides: &[
                    "GD_ResistanceFighter.Materials.ResistanceFighterBody_Mati",
                    "GD_ResistanceFighter.Materials.ResistanceFighterHead_Mati",
                    "Char_GenericMale.Materials.GenericMaleBody_Mati",
                    "Char_GenericMale.Materials.GenericMaleHead01_Mati",
                ],
                anim_sets: &[
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            // Corporal Reiss (`Ice_Dynamic.upk` `WillowAIPawn_1`, `GD_RolandSoldier.Character.Pawn_RolandSoldier`).
            // Audit #22 observed template reads `Skel_BanditMarauder`; Roland / GenericMale kept as fallbacks (UNVERIFIED).
            Self::CorporalReiss => StoryActorSearchHints {
                packages: &[
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                    "Sanctuary_Dynamic.upk",
                ],
                mesh_exports: &[
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                    "Char_Roland.Mesh.Skel_Roland",
                    "Skel_Roland",
                    "Char_GenericMale.Mesh.Skel_GenericMale",
                    "Skel_GenericMale",
                ],
                material_overrides: &[
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder",
                    "Char_Roland.Material.Mati_UpdatedRolandBody",
                    "Char_Roland.Material.Mati_RolandBody",
                    "Char_GenericMale.Materials.GenericMaleBody_Mati",
                ],
                anim_sets: &[
                    "Anim_Bandits.Base_Bandits",
                    "Anim_Bandits.Rifle_Bandits",
                    "Anim_Generic_NPC.Anim_Generic_NPC",
                    "Anim_Generic_NPC.Gestures",
                ],
            },
            Self::BanditBruiser => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "SouthernShelf_Freighter.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &[
                    "Char_Bandit_Bruiser.Mesh.Skel_BanditBruiser",
                    "Skel_BanditBruiser",
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                ],
                material_overrides: &[
                    "Char_Bandit_Bruiser.Materials.Mati_BanditBruiser",
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder",
                ],
                anim_sets: &[
                    "Anim_Bruiser.Base_Bruiser",
                    "Anim_Bandits.Base_Bandits",
                    "Anim_Bandits.Rifle_Bandits",
                ],
            },
            Self::BanditMidget => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                    "SouthernShelf_Freighter.upk",
                    "Ice_Dynamic.upk",
                    "Ice_P.upk",
                ],
                mesh_exports: &[
                    "Char_Bandit_Marauder.Mesh.Skel_BanditMarauder",
                    "Skel_BanditMarauder",
                ],
                material_overrides: &[
                    "Char_Bandit_Marauder.Materials.Mati_BanditMarauder",
                ],
                anim_sets: &[
                    "Anim_Bandits.Base_Bandits",
                    "Anim_Bandits.Pistol_Bandits",
                    "Anim_Bandits.Rifle_Bandits",
                ],
            },
            // Big Bertha (`SouthernShelf_Dynamic.upk` `PopPoint_114`, `GD_CannonTurret.Vehicle.Pawn_CannonTurret`).
            // Cooked `SkeletalMesh` is `Prop_Cannon.Mesh.Skel_Cannon` (2 bones: `Root`, `Cannon`)
            // with `Prop_Cannon.Materials.Mati_Cannon` (`Cannon_Dif` / `Cannon_Nrm`); turret aim
            // is driven procedurally by `AnimTree_CannonTurret` (`WillowSkelControl_TurretConstrained`),
            // while `Anim_SouthernShelf.Anim_Cannon_Bandit` holds gunner clips (**UNVERIFIED** in running game).
            Self::BigBertha => StoryActorSearchHints {
                packages: &[
                    "SouthernShelf_Dynamic.upk",
                    "SouthernShelf_P.upk",
                ],
                mesh_exports: &[
                    "Prop_Cannon.Mesh.Skel_Cannon",
                    "Skel_Cannon",
                    "Char_CannonTurret.Mesh.Skel_CannonTurret",
                    "Skel_CannonTurret",
                ],
                material_overrides: &[
                    "Prop_Cannon.Materials.Mati_Cannon",
                    "Char_CannonTurret.Materials.Mati_CannonTurret",
                ],
                anim_sets: &[
                    "Anim_CannonTurret.Anim_CannonTurret",
                    "Anim_SouthernShelf.Anim_Cannon_Bandit",
                ],
            },
        }
    }
}

/// Crimson Raider red/charcoal `Master_NPC` 3-zone body palette override applied to
/// [`StoryActorArchetype::ResistanceFighter`] body material slots so Crimson Raider guards read
/// distinctly from civilian `CitizenMale` crowds even without separate attached beret/armor meshes
/// (**UNVERIFIED** host palette calibration).
pub const fn crimson_raider_resistance_body_palette() -> StoryCreatureMaterialColors {
    StoryCreatureMaterialColors {
        d_color: [0.34, 0.30, 0.28],
        // Zone A: Crimson Raider red tactical jacket/accents.
        midtone_a: [0.58, 0.08, 0.07],
        hilight_a: [0.82, 0.16, 0.13],
        shadow_a: [0.24, 0.03, 0.03],
        // Zone B: Dark charcoal fatigues.
        midtone_b: [0.16, 0.17, 0.19],
        hilight_b: [0.28, 0.30, 0.33],
        shadow_b: [0.07, 0.08, 0.09],
        // Zone C: Gunmetal charcoal harness/straps.
        midtone_c: [0.22, 0.21, 0.21],
        hilight_c: [0.36, 0.34, 0.34],
        shadow_c: [0.10, 0.09, 0.09],
        highlights_intensity: 2.0,
        shadows_intensity: 2.0,
        emissive_color: None,
        emissive_scale: 1.0,
    }
}

/// High-level gameplay animation role mapped from native `AnimSequence` clip names
/// (host heuristic, **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryAnimRole {
    Idle,
    Move,
    Attack,
    Death,
    Talk,
    /// Active environmental/interaction work loop (e.g. Claptrap digging/rummaging in snow via
    /// `perch_rummagebody_loop`, `stuck_in_snow_loop`, or `pokefire_loop`; **UNVERIFIED**).
    Work,
    /// Greeting wave / attention gesture (e.g. `Wave_var1`, `Wave_var2`, `Claptrap_Clap`;
    /// **UNVERIFIED**).
    Wave,
    /// Real cooked Windshear Waste snow-digging intro sequence (`Anim_Glacial_Claptrap.ClaptrapIntro`,
    /// 901 frames; falls back cleanly to `Work` / `Talk` / `Idle` when absent; **UNVERIFIED**).
    IntroDig,
    /// Real cooked Windshear Waste introduction & ECHO handover sequence
    /// (`Anim_Glacial_Claptrap.Claptrap_Introduction`, 815 frames; falls back cleanly to `Wave` /
    /// `Talk` / `Idle` when absent; **UNVERIFIED**).
    IntroSpeech,
    /// Dedicated presentation track. Never classify it as a gameplay action.
    TitleCard,
    /// Cooked terminal/console typing loop (`Anim_IntroShared_Claptrap.Typing_Loop`,
    /// `Typing_Frustrated`; explicit role not in [`Self::ALL`]; **UNVERIFIED**).
    Typing,
    /// Cooked barge/door transition (`Anim_Glacial_Claptrap.Barge_Door_Enter` / `Exit` / `Idle`,
    /// `ChargeDoor`; explicit role not in [`Self::ALL`]; **UNVERIFIED**).
    DoorEnter,
    /// Cooked blinded idle after Claptrap's eye is stolen (`Anim_Claptrap.idle_Blind*`; explicit
    /// role not in [`Self::ALL`]; **UNVERIFIED**).
    BlindIdle,
    /// Cooked blinded locomotion after Claptrap's eye is stolen (`Anim_Claptrap.Blind_Move_F_var*`;
    /// explicit role not in [`Self::ALL`]; **UNVERIFIED**).
    BlindMove,
    /// Cooked Knuckle Dragger eye-rip ambush clip (`Anim_Glacial.Anim_Knuckledragger.Titlecard_Knuckledragger`,
    /// 301 frames / `10.0333 s`; explicit role not in [`Self::ALL`]; **UNVERIFIED**).
    EyeRip,
    /// Cooked Claptrap eye-rip victim clip (`Anim_Glacial.Anim_Glacial_Claptrap.Titlecard_Knuckledragger_Claptrap`,
    /// 281 frames / `9.3667 s`; explicit role not in [`Self::ALL`]; **UNVERIFIED**).
    EyeRipVictim,
    /// Cooked enemy/NPC hit-stagger or flinch reaction clip (`HitReact`, `Hit_React`, `HardFlinch`,
    /// `Flinch`, `Stagger`, `Knockback`, `Pain`, `Hurt`; explicit role not in [`Self::ALL`],
    /// clamps at final frame; **UNVERIFIED**).
    HitReact,
}

impl StoryAnimRole {
    /// Ordinary fallback order. Title cards and explicit reaction/cutscene roles require an
    /// explicit request.
    pub const ALL: &'static [StoryAnimRole] = &[
        StoryAnimRole::Idle,
        StoryAnimRole::Move,
        StoryAnimRole::Attack,
        StoryAnimRole::Death,
        StoryAnimRole::Talk,
        StoryAnimRole::Work,
        StoryAnimRole::Wave,
        StoryAnimRole::IntroDig,
        StoryAnimRole::IntroSpeech,
    ];

    /// Returns `true` when playback for this role clamps cleanly at its final frame instead of
    /// looping back to standing frame 0 (`Death` holds its collapsed end-frame; `HitReact` plays
    /// once per stagger impulse; **UNVERIFIED** host rule).
    pub const fn clamps_at_end(self) -> bool {
        matches!(self, Self::Death | Self::HitReact)
    }
}

/// Maximum `AnimNotify_AkEvent` entries extracted from one `AnimSequence` export
/// (host guard, **UNVERIFIED**).
const MAX_ANIM_NOTIFIES_PER_SEQUENCE: usize = 256;

/// Maximum finite timestamp accepted for an `AnimNotifyEvent.Time` (seconds; host guard,
/// **UNVERIFIED**).
const MAX_ANIM_NOTIFY_TIME_SEC: f32 = 3600.0;

/// One cooked `AnimNotify_AkEvent` extracted from an `AnimSequence.Notifies` array
/// (**UNVERIFIED** in the running game; property layout observed on installed BL2 packages).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryAnimNotifyAkEvent {
    /// Trigger time in seconds (`AnimNotifyEvent.Time`, strictly finite and `>= 0.0`).
    pub time_sec: f32,
    /// Resolved Wwise event leaf name (e.g. `"Ak_Play_CT_ServoShort_HighPerc"`).
    pub event_name: String,
    /// Full object path of the `AkEvent` asset (e.g. `"Ake_Fol_Claptrap.Ak_Play_CT_ServoShort_HighPerc"`).
    pub event_path: String,
    /// Optional attachment bone name (`AnimNotify_AkEvent.BoneName`; `None` when `"None"` or empty).
    pub bone_name: Option<String>,
}

impl StoryAnimNotifyAkEvent {
    /// Creates a validated [`StoryAnimNotifyAkEvent`], returning `None` when `time_sec` is
    /// non-finite/out-of-bounds or `event_name` is empty.
    pub fn new(
        time_sec: f32,
        event_name: impl Into<String>,
        event_path: impl Into<String>,
        bone_name: Option<String>,
    ) -> Option<Self> {
        if !time_sec.is_finite() || time_sec < 0.0 || time_sec > MAX_ANIM_NOTIFY_TIME_SEC {
            return None;
        }
        let event_name = event_name.into();
        let trimmed = event_name.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
            return None;
        }
        let bone_name = bone_name.and_then(|b| {
            let t = b.trim();
            (!t.is_empty() && !t.eq_ignore_ascii_case("None")).then(|| t.to_string())
        });
        Some(Self {
            time_sec,
            event_name: trimmed.to_string(),
            event_path: event_path.into(),
            bone_name,
        })
    }
}

/// One decoded and skeleton-bound `AnimSequence` clip assigned to a [`StoryAnimRole`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedStoryActorClip {
    pub role: StoryAnimRole,
    pub name: String,
    pub sequence: AnimSequence,
    /// Bone-name-matched clip bound to the actor's [`SkeletalMesh`] via
    /// [`crate::skeletal_lods::bind_sequence_by_bone_name`].
    pub bound: BoundClip,
    /// Clip duration in seconds (`frame_count / frame_rate`, or `0.0` if non-finite/non-positive).
    pub duration_sec: f32,
    /// Cooked `AnimNotify_AkEvent` foley/audio notifies sorted ascending by `(time_sec, event_name)`
    /// (**UNVERIFIED** in the running game).
    pub ak_notifies: Vec<StoryAnimNotifyAkEvent>,
}

impl LoadedStoryActorClip {
    /// Returns `true` when this clip holds its final frame rather than wrapping back to frame 0
    /// (`StoryAnimRole::Death` and `StoryAnimRole::HitReact`; **UNVERIFIED** host rule).
    pub const fn clamps_at_end(&self) -> bool {
        self.role.clamps_at_end()
    }

    /// Resolves a playback timestamp in seconds respecting [`Self::clamps_at_end`]: clamped roles
    /// saturate at the final keyframe time `(frame_count - 1) / frame_rate` so death and flinch
    /// clips hold cleanly without looping back to standing frame 0; looping roles wrap modulo
    /// `frame_count / frame_rate`. Non-finite or negative times sanitize to `0.0` (**UNVERIFIED**).
    pub fn playback_time_sec(&self, time_sec: f32) -> f32 {
        if !time_sec.is_finite() || time_sec <= 0.0 {
            return 0.0;
        }
        let frames = self.bound.frame_count;
        let rate = f64::from(self.bound.frame_rate);
        if frames <= 1 || !(rate.is_finite() && rate > 0.0) {
            return 0.0;
        }
        let t = f64::from(time_sec);
        if self.clamps_at_end() {
            let last_frame_sec = ((frames - 1) as f64) / rate;
            t.min(last_frame_sec) as f32
        } else {
            let loop_len = (frames as f64) / rate;
            if loop_len.is_finite() && loop_len > 0.0 {
                t.rem_euclid(loop_len) as f32
            } else {
                0.0
            }
        }
    }
}

/// Extracted `Master_Creature` 3-zone paint color parameters and optional emissive controls
/// from a `MaterialInstanceConstant` / `Material` chain (`VectorParameterValues` and
/// `ScalarParameterValues`; **UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryCreatureMaterialColors {
    /// Base unmasked linear RGB color (`p_ColorD` / `p_DColor`, default `[1.0, 1.0, 1.0]`).
    pub d_color: [f32; 3],
    /// Zone A (`p_Masks` lower-half R) linear RGB midtone, highlight, and shadow stops.
    pub midtone_a: [f32; 3],
    pub hilight_a: [f32; 3],
    pub shadow_a: [f32; 3],
    /// Zone B (`p_Masks` lower-half G) linear RGB midtone, highlight, and shadow stops.
    pub midtone_b: [f32; 3],
    pub hilight_b: [f32; 3],
    pub shadow_b: [f32; 3],
    /// Zone C (`p_Masks` lower-half B) linear RGB midtone, highlight, and shadow stops.
    pub midtone_c: [f32; 3],
    pub hilight_c: [f32; 3],
    pub shadow_c: [f32; 3],
    /// Upper-half R highlight mask intensity (`p_HighlightsIntensity`, default `2.0`).
    pub highlights_intensity: f32,
    /// Upper-half G shadow mask intensity (`p_ShadowsIntensity`, default `2.0`).
    pub shadows_intensity: f32,
    /// Optional linear RGB emissive color (`p_EmissiveColor`), when non-zero.
    pub emissive_color: Option<[f32; 3]>,
    /// Optional emissive scalar multiplier (`p_EmissiveScale`, default `1.0`).
    pub emissive_scale: f32,
}

/// 3D rigid hand/socket prop attached to a story actor skeleton during scripted or combat beats
/// (e.g. Claptrap's snow-digging shovel during Act 1 `ClaptrapIntro`, ECHO communicator during
/// Act 2 `Claptrap_Introduction`, and Knuckle Dragger's ripped-out Claptrap eye starting at
/// `ToggleEyeOff`; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum StoryHeldPropKind {
    #[default]
    None,
    /// Claptrap's snow-digging shovel (`Prop_Tools.Meshes.Shovel` on `Bone_FingerR_A`).
    Shovel,
    /// Claptrap's ECHO communicator (`prop_interactive.Meshes.Echo_Communicator` on `RightHand` -> `Bone_FingerR_A`).
    EchoDevice,
    /// Claptrap's ripped-out eye held by Knuckle Dragger (`Char_ClapTrap.Meshes.ClapTrapEye` on
    /// `lFinger43`, confirmed live in `ORACLE-LIVE-2` `eye_rip_truth.json`).
    ClaptrapEye,
}

/// Dynamically extracted cooked 3D rigid prop (`StaticMesh`, diffuse/normal RGBA8 textures,
/// parent skeleton bone binding, optional `SkeletalMeshSocket` transform, and
/// `StaticMeshComponent` local transform) for rendering on an animated story actor skeleton
/// (zero hardcoded export indices or world coordinates; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryHeldPropAsset {
    pub kind: StoryHeldPropKind,
    pub mesh_export: String,
    /// Optional cooked `SkeletalMeshSocket.SocketName` (e.g. `"RightHand"`, `"R_Hand_Front"`).
    pub socket_name: Option<String>,
    /// Resolved skeleton bone name (e.g. `"Bone_FingerR_A"`, `"rHand1"`).
    pub bone_name: String,
    /// Resolved index into the parent actor's `SkeletalMesh::bones`.
    pub bone_index: usize,
    /// Socket `RelativeLocation` in parent bone space (`[0.0; 3]` for direct-bone attachments).
    pub socket_location: [f32; 3],
    /// Socket `RelativeRotation` in UE3 rotator units `[pitch, yaw, roll]` (`[0; 3]` for direct bone).
    pub socket_rotation_ru: [i32; 3],
    /// Socket scale (`[1.0; 3]` matching live `SkeletalMeshComponent.Attachments` confirmed in
    /// `oracle_v2/claptrap_props_and_path.json`).
    pub socket_scale: [f32; 3],
    /// `StaticMeshComponent.Translation` relative to the socket/bone frame.
    pub component_translation: [f32; 3],
    /// `StaticMeshComponent.Rotation` in UE3 rotator units `[pitch, yaw, roll]`.
    pub component_rotation_ru: [i32; 3],
    /// Combined `StaticMeshComponent.Scale * Scale3D` applied in prop local space.
    pub component_scale: [f32; 3],
    /// Single-bone rigid `SkeletalMesh` converted 1:1 from LOD 0 of the cooked `StaticMesh` so
    /// `StoryActorLayer` reuses `SkinnedSharedPipelines` cleanly with zero extra GPU pipelines.
    pub mesh: SkeletalMesh,
    /// Per-material-slot decoded RGBA8 diffuse textures parallel to `mesh.materials`.
    pub material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Per-material-slot decoded RGBA8 tangent-space normal maps parallel to `mesh.materials`.
    pub material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
}

/// Complete decoded opening-cast character asset: native LOD 0 skeletal mesh, optional primary
/// and per-material-slot RGBA8 diffuse/normal/mask textures, optional `Master_Creature` 3-zone
/// color palettes, bound animation clips keyed by [`StoryAnimRole`], dynamically extracted 3D
/// held props, and vertical bounds computed directly from decoded vertices for flush ground
/// placement.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedStoryActorAsset {
    pub archetype: StoryActorArchetype,
    pub package_name: String,
    pub mesh_export: String,
    pub mesh: NativeSkeletalMesh,
    /// Optional decoded RGBA8 diffuse texture `(width, height, rgba_bytes)` from the mesh's
    /// dominant material or archetype override (`None` when unavailable or TFC is absent).
    pub diffuse_rgba: Option<(u32, u32, Vec<u8>)>,
    /// Per-material-slot decoded RGBA8 diffuse textures parallel to `mesh.mesh.materials`
    /// (one optional `(width, height, rgba_bytes)` per slot so multi-material characters bind
    /// distinct body/head/accessory textures; slot-role override matching is **UNVERIFIED**).
    pub material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Per-material-slot decoded RGBA8 tangent-space normal maps parallel to `mesh.mesh.materials`
    /// (`p_Normal` on `MaterialInstanceConstant`, or cooked tail / sibling `*_Nrm` on base
    /// `Material`; slot-role override matching is **UNVERIFIED**).
    pub material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Per-material-slot decoded RGBA8 `p_Masks` stacked light/zone textures parallel to
    /// `mesh.mesh.materials` (e.g. `PrimalBeast_Comp` on `Mati_Bullymong` & `Mati_KnuckleDragger`;
    /// slot-role override matching is **UNVERIFIED**).
    pub material_masks: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Per-material-slot extracted `Master_Creature` 3-zone color palettes parallel to
    /// `mesh.mesh.materials` (`p_{A,B,C}Color{Midtone,Hilight,Shadow}`, `p_ColorD`/`p_DColor`,
    /// optional `p_EmissiveColor`/`p_EmissiveScale`; **UNVERIFIED**).
    pub material_creature_colors: Vec<Option<StoryCreatureMaterialColors>>,
    pub clips: DetMap<StoryAnimRole, LoadedStoryActorClip>,
    /// Dynamically extracted 3D rigid props attached to this actor's skeleton (`Shovel`,
    /// `EchoDevice`, `ClaptrapEye`; empty when none apply or packages omit them).
    pub held_props: Vec<StoryHeldPropAsset>,
    /// Unscaled mesh height (`max_z - min_z` in uu) computed from decoded vertices.
    pub bounds_height_uu: f32,
    /// Unscaled lowest vertex Z coordinate (`min_z` in uu) so callers can place feet flush on
    /// `ground_z` via `ground_z - ground_offset_z_uu * scale`.
    pub ground_offset_z_uu: f32,
}

impl LoadedStoryActorAsset {
    /// Returns the dynamically extracted 3D held prop matching `kind`, if loaded for this actor.
    pub fn held_prop(&self, kind: StoryHeldPropKind) -> Option<&StoryHeldPropAsset> {
        self.held_props.iter().find(|p| p.kind == kind)
    }

    /// Lowest vertex Z offset scaled by [`StoryActorArchetype::default_scale`].
    pub fn scaled_ground_offset_z_uu(&self) -> f32 {
        self.ground_offset_z_uu * self.archetype.default_scale()
    }

    /// Total mesh height in uu scaled by [`StoryActorArchetype::default_scale`].
    pub fn scaled_bounds_height_uu(&self) -> f32 {
        self.bounds_height_uu * self.archetype.default_scale()
    }

    /// Bound hit-stagger / flinch clip ([`StoryAnimRole::HitReact`]), when discovered for this
    /// archetype (**UNVERIFIED** host clip mapping).
    pub fn hit_react_clip(&self) -> Option<&LoadedStoryActorClip> {
        self.clips.get(&StoryAnimRole::HitReact)
    }

    /// Bound death / collapse clip ([`StoryAnimRole::Death`]), when discovered for this archetype
    /// (**UNVERIFIED** host clip mapping).
    pub fn death_clip(&self) -> Option<&LoadedStoryActorClip> {
        self.clips.get(&StoryAnimRole::Death)
    }
}

/// Aligns a bound clip's root bone track (bone 0) quaternion conjugation convention with
/// `mesh.bones[0].bind.rotation` (non-identity axis-conversion roots) or with its tracked direct
/// children (identity-root skeletons whose track 0 rotates through large off-vertical tilts;
/// confirmed on cooked `Glacial_Dynamic.upk` `Anim_Glacial.Anim_Knuckledragger.Shot_1`, general
/// heuristic **UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Cooked UE3 `SkeletalMesh` `RefSkeleton` bone 0 can carry a non-identity axis-conversion
/// quaternion (for example `Char_ClapTrap.Meshes.Skel_ClapTrap`'s `Bone_ROOT` bind rotation
/// `[0.5, -0.5, 0.5, -0.5]`) whose native `AnimSequence` track-0 keys decode in the conjugate
/// convention (`[0.5, -0.5, 0.5, +0.5]`, 120 deg off, tipping the character horizontal and
/// half-buried underground). Similarly, identity-root skeletons such as
/// `Char_PrimalBeast.Mesh.Skel_PrimalBeast` (`Root = [0, 0, 0, -1]`) can carry Matinee clips
/// (`Shot_1`) whose track-0 keys tilt deeply off-vertical in the conjugate convention while bone 1
/// (`Hips`) counter-rotates to keep the character upright. Single-bone and pure Z-yaw clips on
/// identity-root skeletons are invariant/unambiguous and are returned unchanged.
///
/// Strictly idempotent. Returns `true` if track 0 was conjugated, `false` otherwise.
pub fn align_root_track_to_bind_convention(mesh: &SkeletalMesh, clip: &mut BoundClip) -> bool {
    let Some(root_bone) = mesh.bones.first() else {
        return false;
    };
    if root_bone.parent.is_some() {
        return false;
    }
    let b = root_bone.bind.rotation;
    if !b.iter().all(|c| c.is_finite()) {
        return false;
    }
    let b_xyz_sq = f64::from(b[0]) * f64::from(b[0])
        + f64::from(b[1]) * f64::from(b[1])
        + f64::from(b[2]) * f64::from(b[2]);
    if b_xyz_sq < 1e-6 {
        return align_tilted_identity_root_via_children(mesh, clip);
    }

    let Some(Some(keys)) = clip.tracks.first_mut() else {
        return false;
    };
    if keys.is_empty() {
        return false;
    }

    // When the bind root tilts the vertical axis (e.g. a 90 deg X-pitch or Maya/Max axis-conversion
    // bind root like `Claptrap`), compare the exact Z-yaw-invariant upright score
    // `z_align(q) = qz^2 + qw^2` on `q_raw = r * conj(b)` vs `q_conj = conj(r) * conj(b)`. For any
    // pure world-Z yaw turn `q_yaw * b` across the full `0..360 deg` circle, `q_yaw` has
    // `qz^2 + qw^2 == 1.0` while its conjugated counterpart carries large X/Y tilt (`UNVERIFIED`
    // host heuristic).
    let bind_unit = normalize_quat_f64(b);
    let tilts_vertical = bind_unit.is_some_and(|bu| (bu[0] * bu[0] + bu[1] * bu[1]) > 0.05);
    let bind_conj = bind_unit.map(quat_conj_f64);

    let mut sum_raw = 0.0f64;
    let mut sum_conj = 0.0f64;
    let mut sum_z_raw = 0.0f64;
    let mut sum_z_conj = 0.0f64;
    let mut finite_keys = 0usize;
    for k in keys.iter() {
        let r = k.rotation;
        if !r.iter().all(|c| c.is_finite()) {
            continue;
        }
        let dot_raw = (f64::from(b[0]) * f64::from(r[0])
            + f64::from(b[1]) * f64::from(r[1])
            + f64::from(b[2]) * f64::from(r[2])
            + f64::from(b[3]) * f64::from(r[3]))
        .abs();
        let dot_conj = (f64::from(b[0]) * -f64::from(r[0])
            + f64::from(b[1]) * -f64::from(r[1])
            + f64::from(b[2]) * -f64::from(r[2])
            + f64::from(b[3]) * f64::from(r[3]))
        .abs();
        sum_raw += dot_raw;
        sum_conj += dot_conj;
        if let (Some(bc), Some(ru)) = (bind_conj, normalize_quat_f64(r)) {
            let d_raw = quat_mul_f64(ru, bc);
            let d_conj = quat_mul_f64(quat_conj_f64(ru), bc);
            sum_z_raw += d_raw[2] * d_raw[2] + d_raw[3] * d_raw[3];
            sum_z_conj += d_conj[2] * d_conj[2] + d_conj[3] * d_conj[3];
        }
        finite_keys += 1;
    }
    if finite_keys == 0 {
        return false;
    }
    let mean_raw = sum_raw / (finite_keys as f64);
    let mean_conj = sum_conj / (finite_keys as f64);
    let mean_z_raw = sum_z_raw / (finite_keys as f64);
    let mean_z_conj = sum_z_conj / (finite_keys as f64);
    let dot_prefers_conj = mean_conj > mean_raw + 0.1 && mean_conj >= 0.85;
    let z_prefers_conj = tilts_vertical
        && ((mean_z_conj > mean_z_raw + 0.25 && mean_z_conj >= 0.80)
            || (mean_z_conj > mean_z_raw + 0.05 && mean_z_conj >= 0.95));
    if dot_prefers_conj || z_prefers_conj {
        for k in keys.iter_mut() {
            k.rotation = conjugate(k.rotation);
        }
        true
    } else {
        false
    }
}

/// Checks whether an identity-root skeleton's track 0 carries off-vertical tilts decoded in the
/// conjugate convention relative to its tracked direct children (e.g. `Skel_PrimalBeast`'s
/// `Root` + counter-rotating `Hips` in cooked `Glacial_Dynamic.upk` `Shot_1`). Single-bone rigs
/// and pure vertical-Z yaw clips are left untouched; strictly idempotent (**UNVERIFIED** general
/// heuristic).
fn align_tilted_identity_root_via_children(mesh: &SkeletalMesh, clip: &mut BoundClip) -> bool {
    let Some(Some(root_keys)) = clip.tracks.first() else {
        return false;
    };
    if root_keys.is_empty() {
        return false;
    }
    let Some(bind_r0) = normalize_quat_f64(mesh.bones[0].bind.rotation) else {
        return false;
    };

    let max_bones = mesh.bones.len().min(clip.tracks.len());
    let mut children: Vec<(usize, [f64; 3])> = Vec::new();
    for idx in 1..max_bones {
        if mesh.bones[idx].parent != Some(0) {
            continue;
        }
        let Some(Some(child_keys)) = clip.tracks.get(idx) else {
            continue;
        };
        if child_keys.is_empty() {
            continue;
        }
        let Some(bind_rc) = normalize_quat_f64(mesh.bones[idx].bind.rotation) else {
            continue;
        };
        let bind_mesh = quat_mul_f64(bind_r0, bind_rc);
        let local_up = quat_rotate_vec_f64(quat_conj_f64(bind_mesh), [0.0, 0.0, 1.0]);
        if local_up.iter().all(|c| c.is_finite()) {
            children.push((idx, local_up));
        }
    }
    if children.is_empty() {
        return false;
    }

    let mut sum_up_raw = 0.0f64;
    let mut sum_up_conj = 0.0f64;
    let mut samples = 0usize;
    for (f, rk) in root_keys.iter().enumerate() {
        let Some(r0) = normalize_quat_f64(rk.rotation) else {
            continue;
        };
        // Skip upright / pure Z-yaw frames where `r0` carries no X/Y vertical tilt.
        let tilt_sq = r0[0] * r0[0] + r0[1] * r0[1];
        if !tilt_sq.is_finite() || tilt_sq <= 0.05 {
            continue;
        }
        let r0_conj = quat_conj_f64(r0);
        for &(child_idx, local_up) in &children {
            let Some(Some(child_keys)) = clip.tracks.get(child_idx) else {
                continue;
            };
            let ck = &child_keys[f.min(child_keys.len() - 1)];
            let Some(rc) = normalize_quat_f64(ck.rotation) else {
                continue;
            };
            let up_raw = quat_rotate_vec_f64(quat_mul_f64(r0, rc), local_up)[2];
            let up_conj = quat_rotate_vec_f64(quat_mul_f64(r0_conj, rc), local_up)[2];
            // Only score informative frames where `r0` and `conj(r0)` actually yield distinct
            // vertical orientations (filtering out degenerate ~180 deg flips where `w ~ 0` and
            // `conj(q) == -q` represents the identical rotation, which would otherwise dilute the
            // convention signal across frames with zero discriminating power).
            if up_raw.is_finite() && up_conj.is_finite() && (up_conj - up_raw).abs() > 0.05 {
                sum_up_raw += up_raw;
                sum_up_conj += up_conj;
                samples += 1;
            }
        }
    }
    if samples == 0 {
        return false;
    }
    let mean_raw = sum_up_raw / (samples as f64);
    let mean_conj = sum_up_conj / (samples as f64);
    if mean_conj > mean_raw + 0.25 && mean_conj >= 0.45 {
        if let Some(Some(keys_mut)) = clip.tracks.first_mut() {
            for k in keys_mut.iter_mut() {
                k.rotation = conjugate(k.rotation);
            }
        }
        true
    } else {
        false
    }
}

fn normalize_quat_f64(q: [f32; 4]) -> Option<[f64; 4]> {
    if !q.iter().all(|c| c.is_finite()) {
        return None;
    }
    let qf = [f64::from(q[0]), f64::from(q[1]), f64::from(q[2]), f64::from(q[3])];
    let norm_sq = qf[0] * qf[0] + qf[1] * qf[1] + qf[2] * qf[2] + qf[3] * qf[3];
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return None;
    }
    let inv = 1.0 / ow_core::num::sqrt_f64(norm_sq);
    if !inv.is_finite() {
        return None;
    }
    Some([qf[0] * inv, qf[1] * inv, qf[2] * inv, qf[3] * inv])
}

fn quat_mul_f64(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn quat_conj_f64(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn quat_rotate_vec_f64(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let u = [q[0], q[1], q[2]];
    let w = q[3];
    let tx = 2.0 * (u[1] * v[2] - u[2] * v[1]);
    let ty = 2.0 * (u[2] * v[0] - u[0] * v[2]);
    let tz = 2.0 * (u[0] * v[1] - u[1] * v[0]);
    let cx = u[1] * tz - u[2] * ty;
    let cy = u[2] * tx - u[0] * tz;
    let cz = u[0] * ty - u[1] * tx;
    [
        v[0] + w * tx + cx,
        v[1] + w * ty + cy,
        v[2] + w * tz + cz,
    ]
}

/// Stabilizes large horizontal root-motion XY drift (`> 48 uu`) on Matinee cinematic clips such as
/// `Anim_Glacial_Claptrap.ClaptrapIntro` (`RootMotion_Move`, 901 frames) so an interactive NPC
/// anchored at its logical world position plays the full cooked animation in place without drifting
/// away from its `[E] TALK` anchor or clipping into nearby geometry (**UNVERIFIED** host helper).
///
/// Inspects both bone 0 (`Bone_ROOT`, parent `None`) and any direct child of bone 0 (such as
/// `Skel_ClapTrap`'s `Bone_WheelFulcrum`, where Matinee locomotion lives in `Bone_ROOT`'s axis-
/// converted local frame). Rotates local translation deltas into mesh space via the normalized
/// parent bind quaternion in `f64` so horizontal XY is always UE3's ground plane regardless of
/// skeleton axis convention, preserves vertical Z bounce/ducking, and leaves small in-place sways
/// (`<= 48 uu`) untouched. Returns `true` if any track's horizontal drift was stabilized.
pub fn stabilize_cinematic_root_xy_drift(mesh: &SkeletalMesh, clip: &mut BoundClip) -> bool {
    rebase_root_motion(mesh, clip, false)
}

/// Reference freeze-pose timestamp (seconds) inside boss title-card clips such as
/// `Anim_Glacial.Anim_Knuckledragger.Shot_1` (`6.10 s` = frame 183 at 30 fps, matching
/// `ow-host::overlay::boss_title_pose_time`'s held roar freeze frame where Knuckle Dragger stands
/// upright on both feet with upper arms raised; confirmed against cooked `Glacial_Dynamic.upk`
/// `Shot_1`, host staging window **UNVERIFIED**).
pub const TITLE_CARD_FREEZE_POSE_REF_SEC: f32 = 6.10;

/// Folds bone 0's animated `(rotation, translation)` track into every direct child bone
/// (`parent == Some(0)`) and resets bone 0 to its static bind transform when rebasing an anchored
/// clip (`!cinematic`) whose unskinned root bone rotates significantly away from bind pose
/// (confirmed on cooked `Glacial_Dynamic.upk` `Shot_1` and `Titlecard_Knuckledragger_Claptrap`,
/// where bone 0 rotates deeply off-vertical while its direct child counter-rotates; without
/// absorbing bone 0 first, independent translation rebasing leaves bone 0 upside-down and flips
/// the rebased child translation underground).
///
/// Exact rigid-body identity for every descendant bone `1..N`. Returns `true` if bone 0 was
/// absorbed into its direct children.
fn absorb_animated_root_into_children(
    mesh: &SkeletalMesh,
    clip: &mut BoundClip,
    root_rot_unit: [f64; 4],
    max_in_place_xy_uu: f64,
    max_in_place_z_uu: f64,
) -> bool {
    let Some(root_bone) = mesh.bones.first() else {
        return false;
    };
    if root_bone.parent.is_some() || !root_bone.bind.translation.iter().all(|c| c.is_finite()) {
        return false;
    }
    // Only fold bone 0 into direct children when no vertices skin directly to bone 0, so every
    // skinned vertex retains its exact rigid-body mesh-space transform.
    let root_has_skinned_verts = mesh.vertices.iter().any(|v| {
        v.influences
            .iter()
            .any(|inf| inf.bone == 0 && inf.weight.is_finite() && inf.weight > 1e-4)
    });
    if root_has_skinned_verts {
        return false;
    }
    let direct_children: Vec<usize> = (1..mesh.bones.len())
        .filter(|&idx| mesh.bones[idx].parent == Some(0))
        .collect();
    if direct_children.is_empty() {
        return false;
    }
    let Some(Some(keys0)) = clip.tracks.first() else {
        return false;
    };
    if keys0.len() < 2 {
        return false;
    }

    let bind_t0 = [
        f64::from(root_bone.bind.translation[0]),
        f64::from(root_bone.bind.translation[1]),
        f64::from(root_bone.bind.translation[2]),
    ];

    let mut root_rot_deviates = false;
    let mut has_large_motion = false;
    let (mut r_min_x, mut r_max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut r_min_y, mut r_max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut r_min_z, mut r_max_z) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in keys0.iter() {
        if let Some(r0) = normalize_quat_f64(k.rotation) {
            let dot = (r0[0] * root_rot_unit[0]
                + r0[1] * root_rot_unit[1]
                + r0[2] * root_rot_unit[2]
                + r0[3] * root_rot_unit[3])
                .abs();
            if dot < 0.999 {
                root_rot_deviates = true;
            }
        }
        if k.translation.iter().all(|c| c.is_finite()) {
            let dx = f64::from(k.translation[0]) - bind_t0[0];
            let dy = f64::from(k.translation[1]) - bind_t0[1];
            let dz = f64::from(k.translation[2]) - bind_t0[2];
            r_min_x = r_min_x.min(dx);
            r_max_x = r_max_x.max(dx);
            r_min_y = r_min_y.min(dy);
            r_max_y = r_max_y.max(dy);
            r_min_z = r_min_z.min(dz);
            r_max_z = r_max_z.max(dz);
            if dx.abs() > max_in_place_xy_uu
                || dy.abs() > max_in_place_xy_uu
                || dz.abs() > max_in_place_z_uu
            {
                has_large_motion = true;
            }
        }
    }
    if !root_rot_deviates {
        return false;
    }
    if (r_max_x - r_min_x) > max_in_place_xy_uu
        || (r_max_y - r_min_y) > max_in_place_xy_uu
        || (r_max_z - r_min_z) > max_in_place_z_uu
    {
        has_large_motion = true;
    }

    let n_frames = clip.frame_count.max(keys0.len());
    let root_samples: Vec<([f64; 4], [f64; 3])> = (0..n_frames)
        .map(|f| {
            let k = &keys0[f.min(keys0.len() - 1)];
            let r0 = normalize_quat_f64(k.rotation).unwrap_or(root_rot_unit);
            let t0 = if k.translation.iter().all(|c| c.is_finite()) {
                [
                    f64::from(k.translation[0]),
                    f64::from(k.translation[1]),
                    f64::from(k.translation[2]),
                ]
            } else {
                bind_t0
            };
            (r0, t0)
        })
        .collect();

    if !has_large_motion {
        for &c in &direct_children {
            let bind_tc = mesh.bones[c].bind.translation;
            if !bind_tc.iter().all(|v| v.is_finite()) {
                continue;
            }
            let bind_tc_f = [
                f64::from(bind_tc[0]),
                f64::from(bind_tc[1]),
                f64::from(bind_tc[2]),
            ];
            let bind_c_mesh = {
                let r = quat_rotate_vec_f64(root_rot_unit, bind_tc_f);
                [bind_t0[0] + r[0], bind_t0[1] + r[1], bind_t0[2] + r[2]]
            };
            let child_keys = clip.tracks.get(c).and_then(Option::as_ref);
            let (mut c_min_x, mut c_max_x) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut c_min_y, mut c_max_y) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut c_min_z, mut c_max_z) = (f64::INFINITY, f64::NEG_INFINITY);
            for (f, &(r0, t0)) in root_samples.iter().enumerate() {
                let tc = child_keys
                    .filter(|ks| !ks.is_empty())
                    .and_then(|ks| {
                        let t = ks[f.min(ks.len() - 1)].translation;
                        t.iter()
                            .all(|v| v.is_finite())
                            .then_some([f64::from(t[0]), f64::from(t[1]), f64::from(t[2])])
                    })
                    .unwrap_or(bind_tc_f);
                let rt = quat_rotate_vec_f64(r0, tc);
                let dx = (t0[0] + rt[0]) - bind_c_mesh[0];
                let dy = (t0[1] + rt[1]) - bind_c_mesh[1];
                let dz = (t0[2] + rt[2]) - bind_c_mesh[2];
                c_min_x = c_min_x.min(dx);
                c_max_x = c_max_x.max(dx);
                c_min_y = c_min_y.min(dy);
                c_max_y = c_max_y.max(dy);
                c_min_z = c_min_z.min(dz);
                c_max_z = c_max_z.max(dz);
                if dx.abs() > max_in_place_xy_uu
                    || dy.abs() > max_in_place_xy_uu
                    || dz.abs() > max_in_place_z_uu
                {
                    has_large_motion = true;
                    break;
                }
            }
            if has_large_motion
                || (c_max_x - c_min_x) > max_in_place_xy_uu
                || (c_max_y - c_min_y) > max_in_place_xy_uu
                || (c_max_z - c_min_z) > max_in_place_z_uu
            {
                has_large_motion = true;
                break;
            }
        }
    }
    if !has_large_motion {
        return false;
    }

    if clip.tracks.len() < mesh.bones.len() {
        clip.tracks.resize(mesh.bones.len(), None);
    }
    let inv_bind_r0 = quat_conj_f64(root_rot_unit);
    for &c in &direct_children {
        let bone_c = &mesh.bones[c];
        let bind_rc = normalize_quat_f64(bone_c.bind.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let bind_tc = if bone_c.bind.translation.iter().all(|v| v.is_finite()) {
            [
                f64::from(bone_c.bind.translation[0]),
                f64::from(bone_c.bind.translation[1]),
                f64::from(bone_c.bind.translation[2]),
            ]
        } else {
            [0.0; 3]
        };
        let existing_keys = clip.tracks.get(c).and_then(Option::as_ref);
        let mut folded = Vec::with_capacity(n_frames);
        for (f, &(r0, t0)) in root_samples.iter().enumerate() {
            let (rc, tc) = existing_keys
                .filter(|ks| !ks.is_empty())
                .map(|ks| {
                    let k = &ks[f.min(ks.len() - 1)];
                    let r = normalize_quat_f64(k.rotation).unwrap_or(bind_rc);
                    let t = if k.translation.iter().all(|v| v.is_finite()) {
                        [
                            f64::from(k.translation[0]),
                            f64::from(k.translation[1]),
                            f64::from(k.translation[2]),
                        ]
                    } else {
                        bind_tc
                    };
                    (r, t)
                })
                .unwrap_or((bind_rc, bind_tc));
            let rc_mesh = quat_mul_f64(r0, rc);
            let rt_c = quat_rotate_vec_f64(r0, tc);
            let tc_mesh = [t0[0] + rt_c[0], t0[1] + rt_c[1], t0[2] + rt_c[2]];
            let rc_local = quat_mul_f64(inv_bind_r0, rc_mesh);
            let tc_local = quat_rotate_vec_f64(
                inv_bind_r0,
                [
                    tc_mesh[0] - bind_t0[0],
                    tc_mesh[1] - bind_t0[1],
                    tc_mesh[2] - bind_t0[2],
                ],
            );
            let next_q = [
                rc_local[0] as f32,
                rc_local[1] as f32,
                rc_local[2] as f32,
                rc_local[3] as f32,
            ];
            let next_t = [tc_local[0] as f32, tc_local[1] as f32, tc_local[2] as f32];
            if next_q.iter().all(|v| v.is_finite()) && next_t.iter().all(|v| v.is_finite()) {
                folded.push(BoneTransform::new(next_q, next_t));
            } else {
                folded.push(bone_c.bind);
            }
        }
        if let Some(slot) = clip.tracks.get_mut(c) {
            *slot = Some(folded);
        }
    }
    if let Some(root_slot) = clip.tracks.get_mut(0) {
        *root_slot = Some(vec![root_bone.bind; n_frames]);
    }
    true
}

/// Remove the absolute scene origin (and optionally any baked Matinee frame-0 vertical yaw) from
/// large motion tracks. Cinematic playback keeps horizontal displacement relative to frame zero
/// (rotated into the rebased heading), including on axis-converted root children. Anchored playback
/// (`cinematic = false`) pins large horizontal drift (`> 48 uu`) and massive vertical cliff-drop
/// elevation offsets (`> 96 uu`) back to bind pose while preserving normal bounce (`<= 96 uu`).
/// **UNVERIFIED** host helper.
fn rebase_root_motion(mesh: &SkeletalMesh, clip: &mut BoundClip, cinematic: bool) -> bool {
    rebase_root_motion_inner(mesh, clip, cinematic, true)
}

fn rebase_root_motion_inner(
    mesh: &SkeletalMesh,
    clip: &mut BoundClip,
    cinematic: bool,
    rebase_frame0_yaw: bool,
) -> bool {
    const MAX_IN_PLACE_XY_SPAN_UU: f64 = 48.0;
    const MAX_IN_PLACE_Z_SPAN_UU: f64 = 96.0;
    let Some(root_bone) = mesh.bones.first() else {
        return false;
    };
    if root_bone.parent.is_some() {
        return false;
    }
    let Some(root_rot_unit) = normalize_quat_f64(root_bone.bind.rotation) else {
        return false;
    };

    let mut stabilized_any = if !cinematic {
        absorb_animated_root_into_children(
            mesh,
            clip,
            root_rot_unit,
            MAX_IN_PLACE_XY_SPAN_UU,
            MAX_IN_PLACE_Z_SPAN_UU,
        )
    } else {
        false
    };
    let max_bones = mesh.bones.len().min(clip.tracks.len());
    for bone_idx in 0..max_bones {
        let bone = &mesh.bones[bone_idx];
        let parent_rot = match (bone_idx, bone.parent) {
            (0, None) => [0.0, 0.0, 0.0, 1.0],
            (_, Some(0)) => root_rot_unit,
            _ => continue,
        };
        let Some(Some(keys)) = clip.tracks.get_mut(bone_idx) else {
            continue;
        };
        if keys.len() < 2 {
            continue;
        }
        let bind_t = bone.bind.translation;
        if !bind_t.iter().all(|c| c.is_finite()) {
            continue;
        }
        let bind_f = [f64::from(bind_t[0]), f64::from(bind_t[1]), f64::from(bind_t[2])];
        let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_z, mut max_z) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut max_abs_xy = 0.0f64;
        let mut max_abs_z = 0.0f64;
        for k in keys.iter() {
            if !k.translation.iter().all(|c| c.is_finite()) {
                continue;
            }
            let delta_local = [
                f64::from(k.translation[0]) - bind_f[0],
                f64::from(k.translation[1]) - bind_f[1],
                f64::from(k.translation[2]) - bind_f[2],
            ];
            let mesh_delta = quat_rotate_vec_f64(parent_rot, delta_local);
            if !mesh_delta.iter().all(|c| c.is_finite()) {
                continue;
            }
            min_x = min_x.min(mesh_delta[0]);
            max_x = max_x.max(mesh_delta[0]);
            min_y = min_y.min(mesh_delta[1]);
            max_y = max_y.max(mesh_delta[1]);
            min_z = min_z.min(mesh_delta[2]);
            max_z = max_z.max(mesh_delta[2]);
            max_abs_xy = max_abs_xy.max(mesh_delta[0].abs()).max(mesh_delta[1].abs());
            max_abs_z = max_abs_z.max(mesh_delta[2].abs());
        }
        if !(min_x.is_finite()
            && max_x.is_finite()
            && min_y.is_finite()
            && max_y.is_finite()
            && min_z.is_finite()
            && max_z.is_finite())
        {
            continue;
        }
        let span_x = max_x - min_x;
        let span_y = max_y - min_y;
        let span_z = max_z - min_z;
        let large_xy = span_x > MAX_IN_PLACE_XY_SPAN_UU
            || span_y > MAX_IN_PLACE_XY_SPAN_UU
            || max_abs_xy > MAX_IN_PLACE_XY_SPAN_UU;
        let large_z = !cinematic
            && (span_z > MAX_IN_PLACE_Z_SPAN_UU || max_abs_z > MAX_IN_PLACE_Z_SPAN_UU);
        if !large_xy && !large_z {
            continue;
        }
        let origin = if keys[0].translation.iter().all(|c| c.is_finite()) {
            let d0 = [
                f64::from(keys[0].translation[0]) - bind_f[0],
                f64::from(keys[0].translation[1]) - bind_f[1],
                f64::from(keys[0].translation[2]) - bind_f[2],
            ];
            quat_rotate_vec_f64(parent_rot, d0)
        } else {
            continue;
        };
        let inv_parent_rot = quat_conj_f64(parent_rot);

        // When a Matinee root track bakes a starting world heading around vertical Z (e.g.
        // `ClaptrapIntro`'s `Bone_WheelFulcrum`), rebase frame-0 vertical yaw to bind forward so
        // the actor faces its host-controlled `yaw_rad` while preserving relative turns and tilt.
        // `TitleCard` clips skip frame-0 yaw rebasing and instead align their freeze-pose heading
        // via `align_title_card_freeze_heading` so an initial approach turn never misorients the
        // roar/freeze pose.
        let mut inv_yaw_mesh: Option<[f64; 4]> = None;
        let mut inv_yaw_local: Option<[f64; 4]> = None;
        if rebase_frame0_yaw
            && large_xy
            && let Some(q0_local) = normalize_quat_f64(keys[0].rotation)
            && let Some(qb_local) = normalize_quat_f64(bone.bind.rotation)
        {
            let q_delta_local = quat_mul_f64(q0_local, quat_conj_f64(qb_local));
            let q_delta_mesh = quat_mul_f64(parent_rot, quat_mul_f64(q_delta_local, inv_parent_rot));
            if q_delta_mesh.iter().all(|c| c.is_finite())
                && q_delta_mesh[0].abs() + q_delta_mesh[1].abs() < 0.25
                && q_delta_mesh[2].abs() > 0.01
            {
                let norm_sq = q_delta_mesh[2] * q_delta_mesh[2] + q_delta_mesh[3] * q_delta_mesh[3];
                if norm_sq.is_finite() && norm_sq > 1e-12 {
                    let inv_n = 1.0 / ow_core::num::sqrt_f64(norm_sq);
                    let yaw_mesh = [0.0, 0.0, q_delta_mesh[2] * inv_n, q_delta_mesh[3] * inv_n];
                    let inv_ym = quat_conj_f64(yaw_mesh);
                    let inv_yl = quat_mul_f64(inv_parent_rot, quat_mul_f64(inv_ym, parent_rot));
                    if inv_ym.iter().all(|c| c.is_finite()) && inv_yl.iter().all(|c| c.is_finite()) {
                        inv_yaw_mesh = Some(inv_ym);
                        inv_yaw_local = Some(inv_yl);
                    }
                }
            }
        }

        let mut wrote_any = false;
        for k in keys.iter_mut() {
            if !k.translation.iter().all(|c| c.is_finite()) {
                continue;
            }
            let delta_local = [
                f64::from(k.translation[0]) - bind_f[0],
                f64::from(k.translation[1]) - bind_f[1],
                f64::from(k.translation[2]) - bind_f[2],
            ];
            let mesh_delta = quat_rotate_vec_f64(parent_rot, delta_local);
            let mut relative = [
                if cinematic { mesh_delta[0] - origin[0] } else { 0.0 },
                if cinematic { mesh_delta[1] - origin[1] } else { 0.0 },
                if large_z { 0.0 } else { mesh_delta[2] - origin[2] },
            ];
            if let Some(inv_ym) = inv_yaw_mesh {
                relative = quat_rotate_vec_f64(inv_ym, relative);
            }
            let pinned_local = quat_rotate_vec_f64(inv_parent_rot, relative);
            let next = [
                (bind_f[0] + pinned_local[0]) as f32,
                (bind_f[1] + pinned_local[1]) as f32,
                (bind_f[2] + pinned_local[2]) as f32,
            ];
            if next.iter().all(|c| c.is_finite()) {
                k.translation = next;
                wrote_any = true;
            }
            if let Some(inv_yl) = inv_yaw_local
                && let Some(kr) = normalize_quat_f64(k.rotation)
            {
                let rebased_q = quat_mul_f64(inv_yl, kr);
                let next_q = [
                    rebased_q[0] as f32,
                    rebased_q[1] as f32,
                    rebased_q[2] as f32,
                    rebased_q[3] as f32,
                ];
                if next_q.iter().all(|c| c.is_finite()) {
                    k.rotation = next_q;
                    wrote_any = true;
                }
            }
        }
        if wrote_any {
            stabilized_any = true;
        }
    }
    stabilized_any
}

/// Evaluates mesh-space bone transforms `(rotation, translation)` at `frame` for `clip` bound to
/// `mesh` (falling back to each bone's bind transform where a track is absent or non-finite).
fn eval_mesh_bone_poses_at_frame(
    mesh: &SkeletalMesh,
    clip: &BoundClip,
    frame: usize,
) -> Vec<([f64; 4], [f64; 3])> {
    let mut world: Vec<([f64; 4], [f64; 3])> = Vec::with_capacity(mesh.bones.len());
    for (idx, bone) in mesh.bones.iter().enumerate() {
        let bind_r = normalize_quat_f64(bone.bind.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let bind_t = if bone.bind.translation.iter().all(|c| c.is_finite()) {
            [
                f64::from(bone.bind.translation[0]),
                f64::from(bone.bind.translation[1]),
                f64::from(bone.bind.translation[2]),
            ]
        } else {
            [0.0; 3]
        };
        let (local_r, local_t) = clip
            .tracks
            .get(idx)
            .and_then(Option::as_ref)
            .and_then(|keys| {
                if keys.is_empty() {
                    return None;
                }
                let k = &keys[frame.min(keys.len() - 1)];
                let r = normalize_quat_f64(k.rotation)?;
                if !k.translation.iter().all(|c| c.is_finite()) {
                    return None;
                }
                Some((
                    r,
                    [
                        f64::from(k.translation[0]),
                        f64::from(k.translation[1]),
                        f64::from(k.translation[2]),
                    ],
                ))
            })
            .unwrap_or((bind_r, bind_t));
        if let Some(parent_idx) = bone.parent
            && let Some(&(pr, pt)) = world.get(parent_idx)
        {
            let wr = quat_mul_f64(pr, local_r);
            let rt = quat_rotate_vec_f64(pr, local_t);
            world.push((wr, [pt[0] + rt[0], pt[1] + rt[1], pt[2] + rt[2]]));
        } else {
            world.push((local_r, local_t));
        }
    }
    world
}

/// Aligns a `StoryAnimRole::TitleCard` clip's rigid-body vertical Z yaw so the character's roaring
/// face and chest face local `+X` (`0 rad`) at `freeze_time_sec` (e.g. `5.90 s` inside
/// `Titlecard_Knuckledragger`, where frame 0 faces `+98°` during the cliff leap while the roar
/// freeze window faces `+18°..+24°`; **UNVERIFIED** host helper).
///
/// Prefers the anatomical `Head`/`Hips` and `LJaw`/`RJaw` horizontal facing direction when those
/// bones exist on `mesh`, falling back to the tracked root/pelvis bone rotation delta relative to
/// bind pose on simpler skeletons. Returns `true` if a non-trivial Z-yaw rebase was applied.
pub fn align_title_card_freeze_heading(
    mesh: &SkeletalMesh,
    clip: &mut BoundClip,
    freeze_time_sec: f32,
) -> bool {
    let Some(root_bone) = mesh.bones.first() else {
        return false;
    };
    if root_bone.parent.is_some() || clip.frame_count == 0 {
        return false;
    }
    let Some(root_rot_unit) = normalize_quat_f64(root_bone.bind.rotation) else {
        return false;
    };
    let ref_frame = if freeze_time_sec.is_finite()
        && freeze_time_sec > 0.0
        && clip.frame_rate.is_finite()
        && clip.frame_rate > 0.0
    {
        let raw = f64::from(freeze_time_sec) * f64::from(clip.frame_rate);
        if raw.is_finite() && raw >= 0.0 {
            (raw.round() as usize).min(clip.frame_count - 1)
        } else {
            0
        }
    } else {
        0
    };

    let world = eval_mesh_bone_poses_at_frame(mesh, clip, ref_frame);

    // 1. Prefer anatomical face/chest horizontal direction (Head relative to Hips/Pelvis, plus
    //    LJaw->RJaw perpendicular face normal when present).
    let find_bone = |exact: &[&str]| -> Option<usize> {
        mesh.bones
            .iter()
            .position(|b| exact.iter().any(|n| b.name.eq_ignore_ascii_case(n)))
    };
    let hips_idx = find_bone(&["Hips", "Pelvis", "Bip01_Pelvis"]);
    let head_idx = find_bone(&["Head", "Bip01_Head"]);
    let rjaw_idx = find_bone(&["RJaw"]);
    let ljaw_idx = find_bone(&["LJaw"]);

    let mut heading_dir: Option<[f64; 2]> = None;
    let torso_unit = hips_idx.zip(head_idx).and_then(|(hi, head_i)| {
        let dx = world[head_i].1[0] - world[hi].1[0];
        let dy = world[head_i].1[1] - world[hi].1[1];
        let len_sq = dx * dx + dy * dy;
        if len_sq.is_finite() && len_sq >= 25.0 {
            let inv = 1.0 / ow_core::num::sqrt_f64(len_sq);
            Some([dx * inv, dy * inv])
        } else {
            None
        }
    });
    let jaw_unit = ljaw_idx.zip(rjaw_idx).and_then(|(li, ri)| {
        // In UE3 +X forward / +Y right, LJaw->RJaw points along +Y (right), so (+dy, -dx) points
        // along +X (face forward).
        let lr_x = world[ri].1[0] - world[li].1[0];
        let lr_y = world[ri].1[1] - world[li].1[1];
        let fx = lr_y;
        let fy = -lr_x;
        let len_sq = fx * fx + fy * fy;
        if len_sq.is_finite() && len_sq >= 1.0 {
            let inv = 1.0 / ow_core::num::sqrt_f64(len_sq);
            Some([fx * inv, fy * inv])
        } else {
            None
        }
    });
    match (torso_unit, jaw_unit) {
        (Some(t), Some(j)) => {
            if t[0] * j[0] + t[1] * j[1] > 0.0 {
                let sx = t[0] + j[0];
                let sy = t[1] + j[1];
                let len_sq = sx * sx + sy * sy;
                if len_sq.is_finite() && len_sq > 1e-6 {
                    let inv = 1.0 / ow_core::num::sqrt_f64(len_sq);
                    heading_dir = Some([sx * inv, sy * inv]);
                }
            } else {
                // When a rearing boss leans its head slightly behind its hips (`dot(torso, jaw) <= 0`),
                // `Head - Hips` XY flips 180 deg backwards whereas `LJaw -> RJaw` perpendicular face
                // normal stays locked onto the creature's true forward facing direction (observed on
                // cooked `Glacial_Dynamic.upk` `Shot_1` frames 174..181; general heuristic `UNVERIFIED`).
                heading_dir = Some(j);
            }
        }
        (Some(t), None) => heading_dir = Some(t),
        (None, Some(j)) => heading_dir = Some(j),
        (None, None) => {}
    }

    // 2. Fallback for skeletons without named Head/Hips (e.g. Claptrap or synthetic root/pelvis
    //    rigs): measure the first tracked root-level bone's mesh-space yaw delta from bind pose at
    //    `ref_frame`.
    if heading_dir.is_none() {
        let max_bones = mesh.bones.len().min(clip.tracks.len());
        for bone_idx in 0..max_bones {
            let bone = &mesh.bones[bone_idx];
            let parent_rot = match (bone_idx, bone.parent) {
                (0, None) => [0.0, 0.0, 0.0, 1.0],
                (_, Some(0)) => root_rot_unit,
                _ => continue,
            };
            let Some(Some(keys)) = clip.tracks.get(bone_idx) else {
                continue;
            };
            if keys.is_empty() {
                continue;
            }
            let k = &keys[ref_frame.min(keys.len() - 1)];
            let Some(qk_local) = normalize_quat_f64(k.rotation) else {
                continue;
            };
            let Some(qb_local) = normalize_quat_f64(bone.bind.rotation) else {
                continue;
            };
            let inv_parent_rot = quat_conj_f64(parent_rot);
            let q_delta_local = quat_mul_f64(qk_local, quat_conj_f64(qb_local));
            let q_delta_mesh = quat_mul_f64(parent_rot, quat_mul_f64(q_delta_local, inv_parent_rot));
            let fwd = quat_rotate_vec_f64(q_delta_mesh, [1.0, 0.0, 0.0]);
            let xy_sq = fwd[0] * fwd[0] + fwd[1] * fwd[1];
            if xy_sq.is_finite() && xy_sq > 0.0225 {
                let inv = 1.0 / ow_core::num::sqrt_f64(xy_sq);
                let cand = [fwd[0] * inv, fwd[1] * inv];
                // Keep scanning direct children if bone 0 is an unrotated root wrapper.
                let is_nontrivial = (cand[0] - 1.0).abs() > 1e-3 || cand[1].abs() > 1e-3;
                if is_nontrivial || bone_idx > 0 {
                    heading_dir = Some(cand);
                    if is_nontrivial {
                        break;
                    }
                }
            }
        }
    }

    let Some([hx, hy]) = heading_dir else {
        return false;
    };
    let facing_yaw = ow_core::num::atan2_f64(hy, hx);
    if !facing_yaw.is_finite() || facing_yaw.abs() <= 0.01 {
        return false;
    }
    let half = -0.5 * facing_yaw;
    let inv_ym = [0.0, 0.0, ow_core::num::sin_f64(half), ow_core::num::cos_f64(half)];
    if !inv_ym.iter().all(|c| c.is_finite()) {
        return false;
    }

    // Apply mesh-space rigid-body Z rotation `-facing_yaw` to bone 0 when tracked (rotating the
    // entire hierarchy cleanly regardless of bone 0's axis-conversion quaternion), or else to
    // every tracked direct child of bone 0.
    let root_tracked = clip
        .tracks
        .first()
        .and_then(Option::as_ref)
        .is_some_and(|keys| !keys.is_empty());
    if root_tracked {
        let Some(Some(keys)) = clip.tracks.first_mut() else {
            return false;
        };
        let bind_t = root_bone.bind.translation;
        let bind_f = if bind_t.iter().all(|c| c.is_finite()) {
            [f64::from(bind_t[0]), f64::from(bind_t[1]), f64::from(bind_t[2])]
        } else {
            [0.0; 3]
        };
        let mut wrote_any = false;
        for k in keys.iter_mut() {
            if k.translation.iter().all(|c| c.is_finite()) {
                let d = [
                    f64::from(k.translation[0]) - bind_f[0],
                    f64::from(k.translation[1]) - bind_f[1],
                    f64::from(k.translation[2]) - bind_f[2],
                ];
                let rd = quat_rotate_vec_f64(inv_ym, d);
                let next_t = [
                    (bind_f[0] + rd[0]) as f32,
                    (bind_f[1] + rd[1]) as f32,
                    (bind_f[2] + rd[2]) as f32,
                ];
                if next_t.iter().all(|c| c.is_finite()) {
                    k.translation = next_t;
                    wrote_any = true;
                }
            }
            if let Some(kr) = normalize_quat_f64(k.rotation) {
                let rq = quat_mul_f64(inv_ym, kr);
                let next_q = [rq[0] as f32, rq[1] as f32, rq[2] as f32, rq[3] as f32];
                if next_q.iter().all(|c| c.is_finite()) {
                    k.rotation = next_q;
                    wrote_any = true;
                }
            }
        }
        return wrote_any;
    }

    let inv_parent_rot = quat_conj_f64(root_rot_unit);
    let inv_yl = quat_mul_f64(inv_parent_rot, quat_mul_f64(inv_ym, root_rot_unit));
    if !inv_yl.iter().all(|c| c.is_finite()) {
        return false;
    }
    let mut wrote_any = false;
    let max_bones = mesh.bones.len().min(clip.tracks.len());
    for bone_idx in 1..max_bones {
        if mesh.bones[bone_idx].parent != Some(0) {
            continue;
        }
        let Some(Some(keys)) = clip.tracks.get_mut(bone_idx) else {
            continue;
        };
        let bind_t = mesh.bones[bone_idx].bind.translation;
        let bind_f = if bind_t.iter().all(|c| c.is_finite()) {
            [f64::from(bind_t[0]), f64::from(bind_t[1]), f64::from(bind_t[2])]
        } else {
            [0.0; 3]
        };
        for k in keys.iter_mut() {
            if k.translation.iter().all(|c| c.is_finite()) {
                let d_local = [
                    f64::from(k.translation[0]) - bind_f[0],
                    f64::from(k.translation[1]) - bind_f[1],
                    f64::from(k.translation[2]) - bind_f[2],
                ];
                let d_mesh = quat_rotate_vec_f64(root_rot_unit, d_local);
                let r_mesh = quat_rotate_vec_f64(inv_ym, d_mesh);
                let r_local = quat_rotate_vec_f64(inv_parent_rot, r_mesh);
                let next_t = [
                    (bind_f[0] + r_local[0]) as f32,
                    (bind_f[1] + r_local[1]) as f32,
                    (bind_f[2] + r_local[2]) as f32,
                ];
                if next_t.iter().all(|c| c.is_finite()) {
                    k.translation = next_t;
                    wrote_any = true;
                }
            }
            if let Some(kr) = normalize_quat_f64(k.rotation) {
                let rq = quat_mul_f64(inv_yl, kr);
                let next_q = [rq[0] as f32, rq[1] as f32, rq[2] as f32, rq[3] as f32];
                if next_q.iter().all(|c| c.is_finite()) {
                    k.rotation = next_q;
                    wrote_any = true;
                }
            }
        }
    }
    wrote_any
}

/// Computes `(ground_offset_z_uu, bounds_height_uu)` directly from decoded [`SkeletalMesh`] vertex
/// Z positions, falling back cleanly to the mesh prefix's bounds when no finite vertices exist.
///
/// The returned `ground_offset_z_uu` is `min_z`, and `bounds_height_uu` is `(max_z - min_z).max(0.0)`.
pub fn compute_mesh_vertical_bounds(
    mesh: &SkeletalMesh,
    fallback_origin_z: f32,
    fallback_extent_z: f32,
) -> (f32, f32) {
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for v in &mesh.vertices {
        let z = v.position[2];
        if z.is_finite() {
            if z < min_z {
                min_z = z;
            }
            if z > max_z {
                max_z = z;
            }
        }
    }
    if min_z.is_finite() && max_z.is_finite() {
        let delta = f64::from(max_z) - f64::from(min_z);
        let height = if delta.is_finite() && delta > 0.0 {
            (delta as f32).min(f32::MAX)
        } else {
            0.0
        };
        if height.is_finite() {
            (min_z, height)
        } else {
            (min_z, 0.0)
        }
    } else if fallback_origin_z.is_finite() && fallback_extent_z.is_finite() {
        let ext = f64::from(fallback_extent_z).abs();
        let ground = f64::from(fallback_origin_z) - ext;
        let height = ext * 2.0;
        let ground_f32 = ground as f32;
        let height_f32 = height as f32;
        if ground_f32.is_finite() && height_f32.is_finite() {
            (ground_f32, height_f32)
        } else {
            (0.0, 0.0)
        }
    } else {
        (0.0, 0.0)
    }
}

/// Refines bind-pose `ground_offset_z_uu` when a creature's bind pose has appendages dangling well
/// below its grounded standing stance (for example `Char_PrimalBeast.Mesh.Skel_PrimalBeast`,
/// whose bind-pose lower fingertips `rFinger13` hang to `-34.26 uu` while its `Idle_var1` stance
/// rests on its feet/knuckles at `-13.6 uu`, lifting Bullymongs and Knuckle Dragger `+21..+30 uu`
/// into the air if raw bind `min_z` is subtracted; observed on cooked `Glacial_P.upk` /
/// `Glacial_Dynamic.upk`, refinement threshold **UNVERIFIED**).
///
/// Samples representative frames across [`StoryAnimRole::Idle`] via linear-blend skinning and
/// refines `ground_offset_z_uu` only when the animated `Idle` minimum vertex Z sits strictly
/// above `bind_ground_offset_z_uu + 6.0 uu` within half the mesh height; otherwise returns
/// `bind_ground_offset_z_uu` unchanged.
pub fn refine_ground_offset_from_idle_clip(
    mesh: &SkeletalMesh,
    clips: &DetMap<StoryAnimRole, LoadedStoryActorClip>,
    bind_ground_offset_z_uu: f32,
    bounds_height_uu: f32,
) -> f32 {
    const HANGING_BIND_THRESHOLD_UU: f64 = 6.0;
    if mesh.vertices.is_empty()
        || mesh.bones.is_empty()
        || !bind_ground_offset_z_uu.is_finite()
        || !(bounds_height_uu.is_finite() && bounds_height_uu > 0.0)
    {
        return bind_ground_offset_z_uu;
    }
    let Some(idle_clip) = clips.get(&StoryAnimRole::Idle) else {
        return bind_ground_offset_z_uu;
    };
    if idle_clip.bound.frame_count == 0 {
        return bind_ground_offset_z_uu;
    }

    let empty_bind = BoundClip::new("Bind", 30.0, 1, vec![None; mesh.bones.len()]);
    let bind_world = eval_mesh_bone_poses_at_frame(mesh, &empty_bind, 0);
    let last = idle_clip.bound.frame_count.saturating_sub(1);
    let sample_frames = [0usize, last / 4, last / 2, (last * 3) / 4, last];
    let mut idle_min_z = f64::INFINITY;

    for &frame in &sample_frames {
        let pose_world = eval_mesh_bone_poses_at_frame(mesh, &idle_clip.bound, frame);
        if pose_world.len() != bind_world.len() {
            continue;
        }
        let skin_xforms: Vec<([f64; 4], [f64; 3])> = bind_world
            .iter()
            .zip(pose_world.iter())
            .map(|(&(br, bt), &(pr, pt))| {
                let dq = quat_mul_f64(pr, quat_conj_f64(br));
                let r_bt = quat_rotate_vec_f64(dq, bt);
                (dq, [pt[0] - r_bt[0], pt[1] - r_bt[1], pt[2] - r_bt[2]])
            })
            .collect();
        for v in &mesh.vertices {
            if !v.position.iter().all(|c| c.is_finite()) {
                continue;
            }
            let p = [
                f64::from(v.position[0]),
                f64::from(v.position[1]),
                f64::from(v.position[2]),
            ];
            let mut z_acc = 0.0f64;
            let mut w_sum = 0.0f64;
            for inf in &v.influences {
                if !(inf.weight.is_finite() && inf.weight > 0.0) {
                    continue;
                }
                if let Some(&(dq, dt)) = skin_xforms.get(inf.bone) {
                    let rp = quat_rotate_vec_f64(dq, p);
                    let w = f64::from(inf.weight);
                    z_acc += (rp[2] + dt[2]) * w;
                    w_sum += w;
                }
            }
            let z = if w_sum > 0.0 { z_acc / w_sum } else { p[2] };
            if z.is_finite() && z < idle_min_z {
                idle_min_z = z;
            }
        }
    }

    let bind_z = f64::from(bind_ground_offset_z_uu);
    let max_reasonable = bind_z + f64::from(bounds_height_uu) * 0.5;
    if idle_min_z.is_finite()
        && idle_min_z > bind_z + HANGING_BIND_THRESHOLD_UU
        && idle_min_z <= max_reasonable
    {
        let refined = idle_min_z as f32;
        if refined.is_finite() {
            return refined;
        }
    }
    bind_ground_offset_z_uu
}

/// Checks whether lowercased `name` contains `token` delimited by non-alphanumeric separators
/// (avoiding false substring hits such as `"paint"` matching `"pain"` or `"skill"` matching `"kill"`).
fn has_anim_token(lower_name: &str, token: &str) -> bool {
    lower_name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token)
}

/// Scores how well `sequence_name` fits `role` (`Some(score)` with higher being better, or `None`
/// if the clip does not match `role`; host heuristic, **UNVERIFIED** in the running game).
pub fn score_story_anim_for_role(sequence_name: &str, role: StoryAnimRole) -> Option<u32> {
    let n = sequence_name.trim().to_ascii_lowercase();
    if n.is_empty() || n.contains("titlecard") || n.contains("phaselock") || n.contains("phase_lock")
    {
        return None;
    }

    match role {
        StoryAnimRole::TitleCard | StoryAnimRole::EyeRip | StoryAnimRole::EyeRipVictim => None,
        StoryAnimRole::HitReact => {
            // Exclude additive-only overlays, deaths, locomotion/idle loops, and outgoing attack hits
            // so `HitReact` only captures full-body hit-stagger / flinch clips (**UNVERIFIED**).
            if n.starts_with("add_")
                || n.contains("_add_")
                || n.contains("death")
                || n.contains("dead")
                || n.contains("neardeath")
                || n.contains("near_death")
                || has_anim_token(&n, "die")
                || has_anim_token(&n, "dies")
                || has_anim_token(&n, "killed")
                || n.contains("explode")
                || n.contains("gib")
                || n.contains("vaporize")
                || n.contains("vapour")
                || n.contains("idle")
                || n.contains("walk")
                || n.contains("run")
                || n.contains("sprint")
                || n.contains("jog")
                || n.contains("patrol")
                || n.contains("move_")
                || n.ends_with("_move")
                || has_anim_token(&n, "move")
                || n.contains("loop")
                || n.contains("turn")
                || n.contains("talk")
                || n.contains("wave")
                || n.contains("perch_")
                || n.contains("spawn")
                || n.contains("blind")
                || n.contains("typing")
                || n.contains("crouch")
                || n.contains("melee_hit")
                || n.contains("attack_hit")
                || n.contains("hitwall")
                || n.starts_with("attack_")
                || n.contains("melee")
                || n.contains("shoot")
                || n.contains("firing")
                || n.contains("throw")
            {
                return None;
            }
            if n == "hitreact"
                || n == "hit_react"
                || n == "hitreact_f"
                || n == "hit_react_f"
                || n == "hitreact_front"
                || n == "hit_react_front"
                || n == "hit_stagger"
                || n == "hitstagger"
                || n == "hardflinch"
                || n == "hard_flinch"
                || n == "flinch_front"
                || n == "flinch_f"
                || n == "stagger_front"
                || n == "stagger_f"
            {
                return Some(100);
            }
            if n.starts_with("hit_react")
                || n.starts_with("hitreact")
                || n.starts_with("hardflinch")
                || n.starts_with("hard_flinch")
                || n.starts_with("hit_stagger")
                || n.starts_with("hitstagger")
            {
                return Some(94);
            }
            if n == "flinch"
                || n == "stagger"
                || n.starts_with("flinch_")
                || n.starts_with("stagger_")
            {
                return Some(90);
            }
            if n.contains("hit_react")
                || n.contains("hitreact")
                || n.contains("hardflinch")
                || n.contains("hard_flinch")
                || n.contains("hit_stagger")
                || n.contains("hitstagger")
                || n.contains("flinch")
                || n.contains("stagger")
            {
                return Some(84);
            }
            if n.contains("knockback") || n.contains("recoil_hit") {
                return Some(76);
            }
            if has_anim_token(&n, "pain") || has_anim_token(&n, "hurt") {
                return Some(68);
            }
            None
        }
        StoryAnimRole::Typing => {
            if n == "typing_loop" {
                return Some(100);
            }
            if n == "typing_frustrated" {
                return Some(92);
            }
            if n == "idle_typing_mad_loop" {
                return Some(84);
            }
            // Keep `idle_typing_loop` below `Work`'s score (80) so `classify_story_anim_role`
            // preserves its existing `StoryAnimRole::Work` classification while still scoring
            // positively when `Typing` is queried directly.
            if n == "idle_typing_loop" {
                return Some(75);
            }
            None
        }
        StoryAnimRole::DoorEnter => {
            if n == "barge_door_enter" {
                return Some(100);
            }
            if n == "anim_claptrap_andopen" || n == "andopen" {
                return Some(96);
            }
            if n == "barge_door_exit" {
                return Some(88);
            }
            if n == "barge_door_idle" {
                return Some(82);
            }
            if n == "chargedoor" {
                return Some(76);
            }
            None
        }
        StoryAnimRole::BlindIdle => {
            // Claptrap must NEVER dance after his eye is ripped out; explicitly reject dance /
            // celebratory clips and prefer calm blind-waiting stances (`idle_Blind_var3`, then
            // `var2`/`var4`) over the flailing base clip (`UNVERIFIED` host ranking heuristic).
            if n.contains("dance") || n.contains("donut") || n.contains("flip_bird") {
                return None;
            }
            if n == "idle_blind_var3" {
                return Some(100);
            }
            if n == "idle_blind_var2" || n == "idle_blind_var4" {
                return Some(96);
            }
            if n.starts_with("idle_blind_var") {
                return Some(92);
            }
            if n == "idle_blind" {
                return Some(88);
            }
            if n.starts_with("idle_blind_panic") {
                return Some(80);
            }
            None
        }
        StoryAnimRole::BlindMove => {
            if n == "blind_move_f_var1" {
                return Some(100);
            }
            if n.starts_with("blind_move_f") {
                return Some(94);
            }
            None
        }
        StoryAnimRole::Death => {
            if n.contains("neardeath") || n.contains("near_death") {
                return None;
            }
            // Grounded front/back collapse clips outrank gib, vaporize, or explosion clips so
            // corpses fall naturally onto the floor and hold their clamped final pose (**UNVERIFIED**).
            let is_gib_or_vaporize = n.contains("gib")
                || n.contains("vaporize")
                || n.contains("vapour")
                || n.contains("disintegrate")
                || n.contains("explode")
                || n.contains("shatter")
                || n.contains("melt");
            if is_gib_or_vaporize {
                if n.contains("death")
                    || has_anim_token(&n, "die")
                    || has_anim_token(&n, "dead")
                    || has_anim_token(&n, "killed")
                {
                    return Some(56);
                }
                if n == "explode"
                    || n.starts_with("explode_")
                    || has_anim_token(&n, "gib")
                    || n.contains("vaporize")
                    || n.contains("vapour")
                {
                    return Some(52);
                }
                return None;
            }
            if n == "death_front"
                || n == "death_back"
                || n == "death_collapse"
                || n == "death_f"
                || n == "death_b"
                || n == "fall_dead"
                || n.contains("death_front")
                || n.contains("death_back")
                || n.contains("death_collapse")
            {
                return Some(104);
            }
            if n == "death"
                || n == "death_var1"
                || n == "death_critical"
                || n == "death_critical_var1"
                || n == "death_ragdoll"
                || n.contains("fall_dead")
            {
                return Some(100);
            }
            if n == "death_head"
                || n.starts_with("death_var")
                || n.starts_with("death_left")
                || n.starts_with("death_right")
                || n.starts_with("death_a")
                || n.starts_with("death_b")
                || n == "collapse_front"
                || n == "collapse_back"
            {
                return Some(92);
            }
            if n.starts_with("death_fire")
                || n.starts_with("death_corrosive")
                || n.starts_with("death_shock")
                || n.starts_with("death_slag")
            {
                return Some(82);
            }
            if n.contains("death") {
                return Some(78);
            }
            if has_anim_token(&n, "collapse") {
                return Some(74);
            }
            if n == "die"
                || n.starts_with("die_")
                || n.ends_with("_die")
                || n.ends_with("_dies")
                || has_anim_token(&n, "killed")
            {
                return Some(70);
            }
            if n == "dead"
                || n.starts_with("dead_")
                || n.ends_with("_dead")
                || n.starts_with("dead1")
            {
                return Some(62);
            }
            None
        }
        StoryAnimRole::Attack => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("cringe")
                || n.contains("flinch")
                || n.contains("dot_")
                || n.contains("pokefire")
                || n.contains("signal_")
                || n.contains("hitwall")
            {
                return None;
            }
            if n == "boss_charge_strike" {
                return Some(100);
            }
            if n == "attack_melee_var1"
                || n == "attack_punch_var1"
                || n == "attack_bite_01"
                || n == "attack_charge_strike"
            {
                return Some(98);
            }
            if n == "attack"
                || n == "melee"
                || n == "shoot"
                || n == "fire"
                || n.starts_with("attack_melee")
                || n.starts_with("attack_punch")
                || n.starts_with("attack_bite")
                || n.starts_with("attack_claw")
                || n.starts_with("melee_weapon_var")
                || n == "attack_headbutt"
            {
                return Some(92);
            }
            if n.starts_with("attack_") && !n.ends_with("_end") && !n.ends_with("_stop") {
                return Some(85);
            }
            if n.contains("melee")
                || n.contains("throw_axe")
                || n.contains("throwrock")
                || n.contains("throw_rock")
                || n.contains("rock_throw")
            {
                return Some(80);
            }
            if n == "add_firing" || n.contains("shoot") || n.contains("firing") {
                return Some(72);
            }
            if (n.contains("attack") || n.contains("punch") || n.contains("bite") || n.contains("claw"))
                && !n.starts_with("perch_")
            {
                return Some(68);
            }
            if n == "fire" || n.starts_with("fire_") || n.ends_with("_fire") {
                return Some(65);
            }
            if n.starts_with("perch_attack") && !n.ends_with("_stop") && !n.ends_with("_end") {
                return Some(30);
            }
            None
        }
        StoryAnimRole::Move => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("turn")
                || n.contains("injured")
                || n.contains("spawn")
                || n.contains("blind")
                || n.contains("panic")
                || n.contains("suicide")
                || n.contains("crouch")
                || n.contains("perch_")
                || n.contains("flinch")
                || n.contains("stagger")
                || n.contains("hitreact")
                || n.contains("hit_react")
                || n.contains("knockback")
                || has_anim_token(&n, "pain")
                || has_anim_token(&n, "hurt")
                || n.starts_with("add_")
                || n.ends_with("_b")
                || n.ends_with("_l")
                || n.ends_with("_r")
            {
                return None;
            }
            if n == "run_f"
                || n == "run_f_var1"
                || n == "move_f_var1"
                || n == "walk_f"
                || n == "jog_f"
            {
                return Some(100);
            }
            if n == "blizzard_move_f" {
                return Some(94);
            }
            if n == "run" || n == "walk" || n == "move" || n == "jog" || n == "sprint" {
                return Some(92);
            }
            if n.starts_with("run_f")
                || n.starts_with("move_f")
                || n.starts_with("walk_f")
                || n.starts_with("sprint_f")
                || n.starts_with("jog_f")
            {
                return Some(88);
            }
            if n == "patrol_f" || n == "patrol_walk_f" {
                return Some(78);
            }
            if n.contains("run") || n.contains("walk") || n.contains("sprint") || n.contains("jog")
                || n.contains("move_f")
            {
                return Some(65);
            }
            None
        }
        StoryAnimRole::Talk => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("cringe")
                || n.contains("flinch")
            {
                return None;
            }
            let is_transition = n.ends_with("_start") || n.ends_with("_end") || n.ends_with("_stop");
            if n == "talk" || n == "talk_loop" || n == "talking_var1" {
                return Some(100);
            }
            if (n.contains("talk") || n.contains("speak") || n.contains("dialogue")) && !is_transition
            {
                return Some(90);
            }
            if (n == "casual_var1"
                || n == "casual_var1_loop"
                || n == "emphatic_var1"
                || n == "emphatic_var1_loop")
                && !is_transition
            {
                return Some(85);
            }
            if (n.starts_with("casual_var")
                || n.starts_with("emphatic_var")
                || n.contains("gesture"))
                && !is_transition
            {
                return Some(75);
            }
            if n.starts_with("wave_var") {
                return Some(65);
            }
            if n.contains("talk") {
                return Some(35);
            }
            None
        }
        StoryAnimRole::Work => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("cringe")
                || n.contains("flinch")
            {
                return None;
            }
            let is_transition = n.ends_with("_start")
                || n.ends_with("_end")
                || n.ends_with("_stop")
                || n.ends_with("_give");
            if is_transition {
                return None;
            }
            if n == "perch_rummagebody_loop" {
                return Some(100);
            }
            if n == "stuck_in_snow_loop" {
                return Some(95);
            }
            if n == "pokefire_loop" {
                return Some(88);
            }
            if n == "idle_typing_loop" || n == "typing_loop" {
                return Some(80);
            }
            if n.contains("rummage") || n.contains("shovel") || n.contains("dig_") || n.ends_with("_dig")
            {
                return Some(74);
            }
            None
        }
        StoryAnimRole::Wave => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("cringe")
                || n.contains("flinch")
            {
                return None;
            }
            let is_transition = n.ends_with("_start") || n.ends_with("_end") || n.ends_with("_stop");
            if is_transition {
                return None;
            }
            if n == "wave_var1" || n == "wave" {
                return Some(100);
            }
            if n.starts_with("wave_var") || n == "wave_loop" {
                return Some(96);
            }
            if n == "claptrap_clap" {
                return Some(92);
            }
            if n == "high_five_loop" || n == "highfive_loop" {
                return Some(88);
            }
            None
        }
        StoryAnimRole::IntroDig => {
            if n == "claptrapintro" {
                return Some(100);
            }
            None
        }
        StoryAnimRole::IntroSpeech => {
            if n == "claptrap_introduction" {
                return Some(100);
            }
            if n == "claptrap_stage_sorry" {
                return Some(90);
            }
            if n == "claptrap_stage_newmission" {
                return Some(84);
            }
            None
        }
        StoryAnimRole::Idle => {
            if n.contains("death")
                || n.contains("dead")
                || n.contains("turn")
                || n.contains("injured")
                || n.contains("leap")
                || n.contains("shutdown")
                || n.contains("blind")
                || n.contains("crouch")
                || n.contains("gunner_")
                || n.contains("driver_")
                || n.contains("closed")
                || n.contains("open")
                || n.contains("perch_")
                || n.contains("dance")
                || n.contains("donut")
                || n.contains("flip_bird")
                || n.contains("typing")
                || n.contains("startled")
                || n.contains("wipebrow")
                || n.contains("debris")
                || n.contains("stomped")
                || n.contains("riding")
                || n.contains("flinch")
                || n.contains("stagger")
                || n.contains("hitreact")
                || n.contains("hit_react")
                || n.contains("knockback")
                || has_anim_token(&n, "pain")
                || has_anim_token(&n, "hurt")
                || n.starts_with("add_")
            {
                return None;
            }
            if n == "idle" {
                return Some(100);
            }
            if n == "idle_var1" || n == "idle_stand" || n == "idle_combat" {
                return Some(96);
            }
            if n.starts_with("idle_var") || n.starts_with("idle_attention") {
                return Some(90);
            }
            // Marcus's Firing Range Target Dummy chained-struggle idle (`Anim_Sanctuary.Anim_Fink`).
            if n == "shield_struggle_2" || n.starts_with("shield_struggle") {
                return Some(86);
            }
            if n == "idle_patrol" || n == "idle_patrol_var1" {
                return Some(82);
            }
            if n.contains("idle") {
                return Some(70);
            }
            None
        }
    }
}

/// Deterministically classifies `sequence_name` into its primary [`StoryAnimRole`], or `None` if
/// it is an unrelated transition, additive aim-offset, perch, or cinematic clip (host heuristic,
/// **UNVERIFIED** in the running game).
pub fn classify_story_anim_role(sequence_name: &str) -> Option<StoryAnimRole> {
    // Check Death before HitReact and Attack so elemental/stagger deaths never classify as
    // HitReact or Attack.
    const ORDER: [StoryAnimRole; 14] = [
        StoryAnimRole::IntroDig,
        StoryAnimRole::IntroSpeech,
        StoryAnimRole::DoorEnter,
        StoryAnimRole::BlindMove,
        StoryAnimRole::BlindIdle,
        StoryAnimRole::Typing,
        StoryAnimRole::Death,
        StoryAnimRole::HitReact,
        StoryAnimRole::Attack,
        StoryAnimRole::Move,
        StoryAnimRole::Wave,
        StoryAnimRole::Work,
        StoryAnimRole::Talk,
        StoryAnimRole::Idle,
    ];
    let mut best: Option<(StoryAnimRole, u32)> = None;
    for role in ORDER {
        if let Some(score) = score_story_anim_for_role(sequence_name, role)
            && best.is_none_or(|(_, best_score)| score > best_score)
        {
            best = Some((role, score));
        }
    }
    best.map(|(role, _)| role)
}

/// Array typer for `MaterialInstanceConstant` (`TextureParameterValues`, `VectorParameterValues`,
/// `ScalarParameterValues`) and base `Material` (`Expressions`) tagged property walks.
struct MaterialArrayTyper;

impl ArrayTyper for MaterialArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(ElementType::Struct("TextureParameterValue".into()))
        } else if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(ElementType::Struct("ScalarParameterValue".into()))
        } else if property.eq_ignore_ascii_case("Expressions") {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

/// Array typer for `AnimSet.TrackBoneNames` fallback matching.
struct AnimSetTrackTyper;

impl ArrayTyper for AnimSetTrackTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("TrackBoneNames") {
            Some(ElementType::Name)
        } else {
            None
        }
    }
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

fn path_leaf(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Finds a `SkeletalMesh` export in `pkg` matching `hints` (ASCII case-insensitive):
/// exact full path first, then exact leaf name, then leaf substring fallback.
fn find_skeletal_mesh_export(pkg: &Package, hints: &[&str]) -> Option<(i32, String)> {
    let mut skel_exports: Vec<(i32, String)> = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(pkg, exp).as_deref() != Some("SkeletalMesh") {
            continue;
        }
        if let Ok(path) = pkg.path_of(exp) {
            skel_exports.push((exp, path));
        }
    }
    if skel_exports.is_empty() {
        return None;
    }

    // Pass 1: exact full path match in hint order.
    for &hint in hints {
        if let Some((exp, path)) = skel_exports
            .iter()
            .find(|(_, p)| p.eq_ignore_ascii_case(hint))
        {
            return Some((*exp, path.clone()));
        }
    }
    // Pass 2: exact leaf name match in hint order.
    for &hint in hints {
        let hint_leaf = path_leaf(hint);
        if let Some((exp, path)) = skel_exports
            .iter()
            .find(|(_, p)| path_leaf(p).eq_ignore_ascii_case(hint_leaf))
        {
            return Some((*exp, path.clone()));
        }
    }
    // Pass 3: ASCII case-insensitive substring match on leaf name.
    for &hint in hints {
        let hint_leaf = path_leaf(hint).to_ascii_lowercase();
        if hint_leaf.is_empty() {
            continue;
        }
        if let Some((exp, path)) = skel_exports
            .iter()
            .find(|(_, p)| path_leaf(p).to_ascii_lowercase().contains(&hint_leaf))
        {
            return Some((*exp, path.clone()));
        }
    }
    None
}

fn find_export_by_path_and_classes(
    pkgs: &[&Package],
    wanted: &str,
    classes: &[&str],
) -> Option<(usize, i32)> {
    let wanted_leaf = path_leaf(wanted);
    // Pass 1: exact path across all packages.
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !classes.iter().any(|c| cls.eq_ignore_ascii_case(c)) {
                continue;
            }
            if pkg
                .path_of(exp)
                .is_ok_and(|p| p.eq_ignore_ascii_case(wanted))
            {
                return Some((pkg_idx, exp));
            }
        }
    }
    // Pass 2: leaf name match across all packages.
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !classes.iter().any(|c| cls.eq_ignore_ascii_case(c)) {
                continue;
            }
            if pkg
                .path_of(exp)
                .is_ok_and(|p| path_leaf(&p).eq_ignore_ascii_case(wanted_leaf))
            {
                return Some((pkg_idx, exp));
            }
        }
    }
    None
}

fn find_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffuseParamMatch {
    Priority(u32),
    ExplicitlyNonDiffuse,
    Unknown,
}

fn classify_diffuse_param(param_name: &str) -> DiffuseParamMatch {
    let lower = param_name.to_ascii_lowercase();
    if lower.contains("reflect")
        || lower.contains("env")
        || lower.contains("cube")
        || lower.contains("skybox")
        || lower.contains("spec")
        || lower.contains("rough")
        || lower.contains("gloss")
        || lower.contains("norm")
        || lower.contains("nrm")
        || lower.contains("bump")
        || lower.contains("mask")
        || lower.contains("comp")
        || lower.contains("emissive")
        || lower.contains("emis")
        || lower.contains("detail")
        || lower.contains("pattern")
        || lower.contains("decal")
        || lower.contains("fireeffect")
    {
        return DiffuseParamMatch::ExplicitlyNonDiffuse;
    }
    if lower == "p_diffuse" {
        DiffuseParamMatch::Priority(100)
    } else if lower == "diffuse" || lower == "diffusetexture" {
        DiffuseParamMatch::Priority(95)
    } else if lower == "basecolor" || lower == "color" || lower == "albedo" {
        DiffuseParamMatch::Priority(85)
    } else if lower.contains("diffuse") || lower.ends_with("_dif") || lower.ends_with("_diff") {
        DiffuseParamMatch::Priority(75)
    } else {
        DiffuseParamMatch::Unknown
    }
}

fn diffuse_param_priority(param_name: &str) -> Option<u32> {
    match classify_diffuse_param(param_name) {
        DiffuseParamMatch::Priority(score) => Some(score),
        DiffuseParamMatch::ExplicitlyNonDiffuse | DiffuseParamMatch::Unknown => None,
    }
}

fn diffuse_tex_path_priority(tex_path: &str) -> Option<u32> {
    let full = tex_path.to_ascii_lowercase();
    let leaf = path_leaf(tex_path).to_ascii_lowercase();
    if full.contains("skybox")
        || leaf.contains("normal")
        || leaf.ends_with("_nrm")
        || leaf.ends_with("_n")
        || leaf.ends_with("_nm")
        || leaf.ends_with("_comp")
        || leaf.ends_with("_msk")
        || leaf.contains("mask")
        || leaf.contains("emis")
        || leaf.contains("stub")
        || leaf.contains("missingtexture")
        || leaf.contains("reflect")
        || leaf.contains("cube")
        || leaf.contains("skybox")
        || leaf.contains("r2tex_")
        || leaf.contains("env")
        || leaf.contains("spec")
        || leaf.contains("rough")
        || leaf.contains("gloss")
        || leaf.contains("bump")
        || leaf.contains("detail")
    {
        return None;
    }
    if leaf.ends_with("_dif") || leaf.ends_with("_diff") || leaf.ends_with("_d") {
        Some(90)
    } else if leaf.contains("dif") || leaf.contains("color") || leaf.contains("albedo") {
        Some(70)
    } else {
        Some(40)
    }
}

fn normal_param_priority(param_name: &str) -> Option<u32> {
    let lower = param_name.to_ascii_lowercase();
    if lower.contains("detail")
        || lower.contains("reflect")
        || lower.contains("env")
        || lower.contains("cube")
        || lower.contains("skybox")
        || lower.contains("diffuse")
        || lower.ends_with("_dif")
        || lower.contains("mask")
        || lower.contains("comp")
        || lower.contains("spec")
    {
        return None;
    }
    if lower == "p_normal" {
        Some(100)
    } else if lower == "p_normalmap"
        || lower == "normal"
        || lower == "normalmap"
        || lower == "normaltexture"
    {
        Some(95)
    } else if lower == "p_normalscopesemissive" {
        Some(90)
    } else if lower.contains("normal") || lower.contains("nrm") || lower.contains("bump") {
        Some(80)
    } else {
        None
    }
}

fn normal_tex_path_priority(tex_path: &str) -> Option<u32> {
    let full = tex_path.to_ascii_lowercase();
    let leaf = path_leaf(tex_path).to_ascii_lowercase();
    if full.contains("skybox")
        || leaf.contains("reflect")
        || leaf.contains("cube")
        || leaf.contains("skybox")
        || leaf.contains("r2tex_")
        || leaf.contains("stub")
        || leaf.contains("missingtexture")
        || leaf.contains("detail")
        || leaf.ends_with("_dif")
        || leaf.ends_with("_diff")
        || leaf.ends_with("_comp")
    {
        return None;
    }
    if leaf.ends_with("_nrm") {
        Some(95)
    } else if leaf.ends_with("_norm") || leaf.ends_with("_normal") || leaf.ends_with("_nm") {
        Some(90)
    } else if leaf.contains("_nrm") || leaf.contains("normal") {
        Some(75)
    } else {
        None
    }
}

fn masks_param_priority(param_name: &str) -> Option<u32> {
    let lower = param_name.to_ascii_lowercase();
    if lower.contains("opacity")
        || lower.contains("alpha")
        || lower.contains("emis")
        || lower.contains("detail")
        || lower.contains("norm")
        || lower.contains("nrm")
        || lower.contains("diffuse")
        || lower.ends_with("_dif")
        || lower.contains("reflect")
        || lower.contains("cube")
        || lower.contains("skybox")
    {
        return None;
    }
    if lower == "p_masks" {
        Some(100)
    } else if lower == "p_mask" || lower == "masks" || lower == "mask" {
        Some(90)
    } else if lower == "p_comp" {
        Some(85)
    } else if lower.contains("mask") {
        Some(70)
    } else {
        None
    }
}

fn masks_tex_path_priority(tex_path: &str) -> Option<u32> {
    let full = tex_path.to_ascii_lowercase();
    let leaf = path_leaf(tex_path).to_ascii_lowercase();
    if full.contains("skybox")
        || leaf.contains("reflect")
        || leaf.contains("cube")
        || leaf.contains("skybox")
        || leaf.contains("r2tex_")
        || leaf.contains("stub")
        || leaf.contains("missingtexture")
        || leaf.contains("normal")
        || leaf.ends_with("_nrm")
        || leaf.ends_with("_dif")
        || leaf.ends_with("_diff")
    {
        return None;
    }
    if leaf.ends_with("_comp") {
        Some(95)
    } else if leaf.ends_with("_masks") || leaf.ends_with("_mask") || leaf.ends_with("_msk") {
        Some(90)
    } else {
        None
    }
}

fn is_texture2d_ref(pkg: &Package, r: i32) -> bool {
    if r > 0 {
        export_class_leaf(pkg, r).is_some_and(|c| c.eq_ignore_ascii_case("Texture2D"))
    } else if r < 0 {
        pkg.object(r)
            .ok()
            .is_some_and(|o| o.class_name.eq_ignore_ascii_case("Texture2D"))
    } else {
        false
    }
}

/// Reads the cooked UE3 832/46 `FMaterialResource` texture export/import references from a base
/// `Engine.Material`'s untagged tail (`crate::scene::cooked_texture_references`) and returns the
/// resolved `Texture2D` object paths.
fn cooked_material_texture_paths(pkg: &Package, exp: i32, walked_end: usize) -> Vec<String> {
    let Ok(obj) = pkg.object(exp) else {
        return Vec::new();
    };
    let (Ok(start), Ok(size)) = (usize::try_from(obj.offset), usize::try_from(obj.size)) else {
        return Vec::new();
    };
    let Some(end) = start.checked_add(size) else {
        return Vec::new();
    };
    let Some(tail_start) = start.checked_add(walked_end) else {
        return Vec::new();
    };
    if tail_start >= end || end > pkg.data.len() {
        return Vec::new();
    }
    let tail = &pkg.data[tail_start..end];
    let Ok(refs) = crate::scene::cooked_texture_references(tail) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in refs {
        if r == 0 || !is_texture2d_ref(pkg, r) {
            continue;
        }
        if let Ok(path) = pkg.path_of(r) {
            out.push(path);
        }
    }
    out
}

fn strip_material_prefix(leaf: &str) -> &str {
    for prefix in ["Mati_", "Mat_", "M_"] {
        if leaf.len() > prefix.len()
            && leaf.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            return &leaf[prefix.len()..];
        }
    }
    leaf
}

/// Secondary sibling fallback for base `Engine.Material` assets whose cooked `Expressions` were
/// stripped and whose `FMaterialResource` tail yields no matching `Texture2D`: searches
/// `<OuterGroup>.Textures.<Stem><suffix>` (and `<OuterGroup>.Texture.<Stem><suffix>` / leaf
/// `<Stem><suffix>` after stripping `Mat_`/`M_`; **UNVERIFIED** host heuristic).
fn sibling_texture_path_for_material(
    pkgs: &[&Package],
    mat_path: &str,
    suffix: &str,
) -> Option<String> {
    let leaf = path_leaf(mat_path);
    let stem = strip_material_prefix(leaf);
    if stem.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = Vec::with_capacity(3);
    if let Some((outer_group, _)) = mat_path.split_once('.')
        && !outer_group.is_empty()
    {
        candidates.push(format!("{outer_group}.Textures.{stem}{suffix}"));
        candidates.push(format!("{outer_group}.Texture.{stem}{suffix}"));
    }
    candidates.push(format!("{stem}{suffix}"));
    for cand in candidates {
        if let Some((p_idx, exp)) = find_export_by_path_and_classes(pkgs, &cand, &["Texture2D"])
            && let Ok(resolved) = pkgs[p_idx].path_of(exp)
        {
            return Some(resolved);
        }
    }
    None
}

/// Resolves the diffuse `Texture2D` export path referenced by a `MaterialInstanceConstant` (walking
/// its `Parent` chain up to [`MAX_MATERIAL_PARENT_DEPTH`], cycle-safe) or a base `Material`
/// (`Expressions` -> `Texture`, cooked `FMaterialResource` referenced textures, and sibling
/// `<OuterGroup>.Textures.<Stem>_Dif` fallback), searching across `pkgs`.
pub fn resolve_diffuse_texture_path_from_material(
    pkgs: &[&Package],
    material_path: &str,
) -> Option<String> {
    let mut visited: DetSet<String> = DetSet::new();
    let mut current = material_path.to_string();

    for _ in 0..MAX_MATERIAL_PARENT_DEPTH {
        let key = current.to_ascii_lowercase();
        if key.is_empty() || key == "none" || !visited.insert(key) {
            return None;
        }
        let Some((pkg_idx, exp)) = find_export_by_path_and_classes(
            pkgs,
            &current,
            &["MaterialInstanceConstant", "Material"],
        ) else {
            return None;
        };
        let pkg = pkgs[pkg_idx];
        let cls = export_class_leaf(pkg, exp)?;
        let Ok(walked) = props::read_tagged(
            pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &MaterialArrayTyper,
        ) else {
            return None;
        };

        if cls.eq_ignore_ascii_case("MaterialInstanceConstant") {
            let mut best: Option<(u32, String)> = None;
            let mut parent_path: Option<String> = None;

            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("Parent")
                    && let PropValue::Object(parent_ref) = entry.value
                    && parent_ref != 0
                    && let Ok(p) = pkg.path_of(parent_ref)
                {
                    parent_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        let PropValue::Struct { fields, .. } = item else {
                            continue;
                        };
                        let Some(PropValue::Name(param_name)) =
                            find_struct_field(fields, "ParameterName")
                        else {
                            continue;
                        };
                        let Some(PropValue::Object(tex_ref)) =
                            find_struct_field(fields, "ParameterValue")
                        else {
                            continue;
                        };
                        if *tex_ref == 0 {
                            continue;
                        }
                        let Some(score) = diffuse_param_priority(param_name) else {
                            continue;
                        };
                        let Ok(tex_path) = pkg.path_of(*tex_ref) else {
                            continue;
                        };
                        if diffuse_tex_path_priority(&tex_path).is_none() {
                            continue;
                        }
                        if best.as_ref().is_none_or(|(b, _)| score > *b) {
                            best = Some((score, tex_path));
                        }
                    }
                }
            }
            if let Some((_, tex_path)) = best {
                return Some(tex_path);
            }
            if let Some(next_parent) = parent_path {
                current = next_parent;
                continue;
            }
            return None;
        } else {
            // Base `Material`: inspect `Expressions` (never falling back to path priority when
            // `ParameterName` is explicitly non-diffuse such as `P_SimpleReflect`), then inspect
            // cooked `FMaterialResource` referenced `Texture2D` entries, then sibling `*_Dif`.
            let mut best: Option<(u32, String)> = None;
            for entry in &walked.entries {
                if entry.index != 0 || !entry.name.eq_ignore_ascii_case("Expressions") {
                    continue;
                }
                let PropValue::Array(items) = &entry.value else {
                    continue;
                };
                for item in items {
                    let PropValue::Object(expr_ref) = *item else {
                        continue;
                    };
                    if expr_ref <= 0 {
                        continue;
                    }
                    let Ok(expr_walked) = props::read_tagged(
                        pkg,
                        expr_ref,
                        SKELETAL_MESH_PROPERTY_OFFSET,
                        &props::NoArrayTypes,
                    ) else {
                        continue;
                    };
                    let mut param_name: Option<&str> = None;
                    let mut tex_ref: Option<i32> = None;
                    for field in &expr_walked.entries {
                        if field.index != 0 {
                            continue;
                        }
                        if field.name.eq_ignore_ascii_case("ParameterName")
                            && let PropValue::Name(ref s) = field.value
                        {
                            param_name = Some(s.as_str());
                        } else if field.name.eq_ignore_ascii_case("Texture")
                            && let PropValue::Object(r) = field.value
                            && r != 0
                        {
                            tex_ref = Some(r);
                        }
                    }
                    let Some(r) = tex_ref else { continue };
                    let Ok(tex_path) = pkg.path_of(r) else {
                        continue;
                    };
                    let score = match param_name.map(classify_diffuse_param) {
                        Some(DiffuseParamMatch::ExplicitlyNonDiffuse) => None,
                        Some(DiffuseParamMatch::Priority(s)) => {
                            diffuse_tex_path_priority(&tex_path).map(|_| s)
                        }
                        Some(DiffuseParamMatch::Unknown) | None => {
                            diffuse_tex_path_priority(&tex_path)
                        }
                    };
                    if let Some(score) = score
                        && best.as_ref().is_none_or(|(b, _)| score > *b)
                    {
                        best = Some((score, tex_path));
                    }
                }
            }
            for tex_path in cooked_material_texture_paths(pkg, exp, walked.end) {
                if let Some(score) = diffuse_tex_path_priority(&tex_path)
                    && best.as_ref().is_none_or(|(b, _)| score > *b)
                {
                    best = Some((score, tex_path));
                }
            }
            return best
                .map(|(_, tex_path)| tex_path)
                .or_else(|| sibling_texture_path_for_material(pkgs, &current, "_Dif"));
        }
    }
    None
}

/// Resolves the tangent-space normal map `Texture2D` export path referenced by a
/// `MaterialInstanceConstant` (`p_Normal` along its `Parent` chain) or a base `Material`
/// (`Expressions`, cooked `FMaterialResource` texture refs, or sibling `<OuterGroup>.Textures.<Stem>_Nrm`).
pub fn resolve_normal_texture_path_from_material(
    pkgs: &[&Package],
    material_path: &str,
) -> Option<String> {
    let mut visited: DetSet<String> = DetSet::new();
    let mut current = material_path.to_string();

    for _ in 0..MAX_MATERIAL_PARENT_DEPTH {
        let key = current.to_ascii_lowercase();
        if key.is_empty() || key == "none" || !visited.insert(key) {
            return None;
        }
        let Some((pkg_idx, exp)) = find_export_by_path_and_classes(
            pkgs,
            &current,
            &["MaterialInstanceConstant", "Material"],
        ) else {
            return None;
        };
        let pkg = pkgs[pkg_idx];
        let cls = export_class_leaf(pkg, exp)?;
        let Ok(walked) = props::read_tagged(
            pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &MaterialArrayTyper,
        ) else {
            return None;
        };

        if cls.eq_ignore_ascii_case("MaterialInstanceConstant") {
            let mut best: Option<(u32, String)> = None;
            let mut parent_path: Option<String> = None;
            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("Parent")
                    && let PropValue::Object(parent_ref) = entry.value
                    && parent_ref != 0
                    && let Ok(p) = pkg.path_of(parent_ref)
                {
                    parent_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        let PropValue::Struct { fields, .. } = item else {
                            continue;
                        };
                        let Some(PropValue::Name(param_name)) =
                            find_struct_field(fields, "ParameterName")
                        else {
                            continue;
                        };
                        let Some(PropValue::Object(tex_ref)) =
                            find_struct_field(fields, "ParameterValue")
                        else {
                            continue;
                        };
                        if *tex_ref == 0 {
                            continue;
                        }
                        let Some(score) = normal_param_priority(param_name) else {
                            continue;
                        };
                        let Ok(tex_path) = pkg.path_of(*tex_ref) else {
                            continue;
                        };
                        if best.as_ref().is_none_or(|(b, _)| score > *b) {
                            best = Some((score, tex_path));
                        }
                    }
                }
            }
            if let Some((_, tex_path)) = best {
                return Some(tex_path);
            }
            if let Some(next_parent) = parent_path {
                current = next_parent;
                continue;
            }
            return None;
        } else {
            let mut best: Option<(u32, String)> = None;
            for entry in &walked.entries {
                if entry.index != 0 || !entry.name.eq_ignore_ascii_case("Expressions") {
                    continue;
                }
                let PropValue::Array(items) = &entry.value else {
                    continue;
                };
                for item in items {
                    let PropValue::Object(expr_ref) = *item else {
                        continue;
                    };
                    if expr_ref <= 0 {
                        continue;
                    }
                    let Ok(expr_walked) = props::read_tagged(
                        pkg,
                        expr_ref,
                        SKELETAL_MESH_PROPERTY_OFFSET,
                        &props::NoArrayTypes,
                    ) else {
                        continue;
                    };
                    let mut param_name: Option<&str> = None;
                    let mut tex_ref: Option<i32> = None;
                    for field in &expr_walked.entries {
                        if field.index != 0 {
                            continue;
                        }
                        if field.name.eq_ignore_ascii_case("ParameterName")
                            && let PropValue::Name(ref s) = field.value
                        {
                            param_name = Some(s.as_str());
                        } else if field.name.eq_ignore_ascii_case("Texture")
                            && let PropValue::Object(r) = field.value
                            && r != 0
                        {
                            tex_ref = Some(r);
                        }
                    }
                    let Some(r) = tex_ref else { continue };
                    let Ok(tex_path) = pkg.path_of(r) else {
                        continue;
                    };
                    let score = param_name
                        .and_then(normal_param_priority)
                        .or_else(|| {
                            if param_name.is_none() {
                                normal_tex_path_priority(&tex_path)
                            } else {
                                None
                            }
                        });
                    if let Some(score) = score
                        && best.as_ref().is_none_or(|(b, _)| score > *b)
                    {
                        best = Some((score, tex_path));
                    }
                }
            }
            for tex_path in cooked_material_texture_paths(pkg, exp, walked.end) {
                if let Some(score) = normal_tex_path_priority(&tex_path)
                    && best.as_ref().is_none_or(|(b, _)| score > *b)
                {
                    best = Some((score, tex_path));
                }
            }
            return best
                .map(|(_, tex_path)| tex_path)
                .or_else(|| sibling_texture_path_for_material(pkgs, &current, "_Nrm"));
        }
    }
    None
}

/// Resolves the `p_Masks` stacked light/zone `Texture2D` export path (such as `PrimalBeast_Comp`
/// on `Mati_Bullymong` & `Mati_KnuckleDragger`) referenced by a `MaterialInstanceConstant` chain
/// or base `Material`.
pub fn resolve_masks_texture_path_from_material(
    pkgs: &[&Package],
    material_path: &str,
) -> Option<String> {
    let mut visited: DetSet<String> = DetSet::new();
    let mut current = material_path.to_string();

    for _ in 0..MAX_MATERIAL_PARENT_DEPTH {
        let key = current.to_ascii_lowercase();
        if key.is_empty() || key == "none" || !visited.insert(key) {
            return None;
        }
        let Some((pkg_idx, exp)) = find_export_by_path_and_classes(
            pkgs,
            &current,
            &["MaterialInstanceConstant", "Material"],
        ) else {
            return None;
        };
        let pkg = pkgs[pkg_idx];
        let cls = export_class_leaf(pkg, exp)?;
        let Ok(walked) = props::read_tagged(
            pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &MaterialArrayTyper,
        ) else {
            return None;
        };

        if cls.eq_ignore_ascii_case("MaterialInstanceConstant") {
            let mut best: Option<(u32, String)> = None;
            let mut parent_path: Option<String> = None;
            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("Parent")
                    && let PropValue::Object(parent_ref) = entry.value
                    && parent_ref != 0
                    && let Ok(p) = pkg.path_of(parent_ref)
                {
                    parent_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        let PropValue::Struct { fields, .. } = item else {
                            continue;
                        };
                        let Some(PropValue::Name(param_name)) =
                            find_struct_field(fields, "ParameterName")
                        else {
                            continue;
                        };
                        let Some(PropValue::Object(tex_ref)) =
                            find_struct_field(fields, "ParameterValue")
                        else {
                            continue;
                        };
                        if *tex_ref == 0 {
                            continue;
                        }
                        let Some(score) = masks_param_priority(param_name) else {
                            continue;
                        };
                        let Ok(tex_path) = pkg.path_of(*tex_ref) else {
                            continue;
                        };
                        if best.as_ref().is_none_or(|(b, _)| score > *b) {
                            best = Some((score, tex_path));
                        }
                    }
                }
            }
            if let Some((_, tex_path)) = best {
                return Some(tex_path);
            }
            if let Some(next_parent) = parent_path {
                current = next_parent;
                continue;
            }
            return None;
        } else {
            let mut best: Option<(u32, String)> = None;
            for entry in &walked.entries {
                if entry.index != 0 || !entry.name.eq_ignore_ascii_case("Expressions") {
                    continue;
                }
                let PropValue::Array(items) = &entry.value else {
                    continue;
                };
                for item in items {
                    let PropValue::Object(expr_ref) = *item else {
                        continue;
                    };
                    if expr_ref <= 0 {
                        continue;
                    }
                    let Ok(expr_walked) = props::read_tagged(
                        pkg,
                        expr_ref,
                        SKELETAL_MESH_PROPERTY_OFFSET,
                        &props::NoArrayTypes,
                    ) else {
                        continue;
                    };
                    let mut param_name: Option<&str> = None;
                    let mut tex_ref: Option<i32> = None;
                    for field in &expr_walked.entries {
                        if field.index != 0 {
                            continue;
                        }
                        if field.name.eq_ignore_ascii_case("ParameterName")
                            && let PropValue::Name(ref s) = field.value
                        {
                            param_name = Some(s.as_str());
                        } else if field.name.eq_ignore_ascii_case("Texture")
                            && let PropValue::Object(r) = field.value
                            && r != 0
                        {
                            tex_ref = Some(r);
                        }
                    }
                    let Some(r) = tex_ref else { continue };
                    let Ok(tex_path) = pkg.path_of(r) else {
                        continue;
                    };
                    let score = param_name
                        .and_then(masks_param_priority)
                        .or_else(|| {
                            if param_name.is_none() {
                                masks_tex_path_priority(&tex_path)
                            } else {
                                None
                            }
                        });
                    if let Some(score) = score
                        && best.as_ref().is_none_or(|(b, _)| score > *b)
                    {
                        best = Some((score, tex_path));
                    }
                }
            }
            for tex_path in cooked_material_texture_paths(pkg, exp, walked.end) {
                if let Some(score) = masks_tex_path_priority(&tex_path)
                    && best.as_ref().is_none_or(|(b, _)| score > *b)
                {
                    best = Some((score, tex_path));
                }
            }
            return best.map(|(_, tex_path)| tex_path);
        }
    }
    None
}

fn parse_linear_color_rgb(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(v.clamp(0.0, 64.0)),
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

/// Extracts `Master_Creature` 3-zone paint color parameters (`p_{A,B,C}Color{Midtone,Hilight,Shadow}`,
/// `p_ColorD`/`p_DColor`, `p_HighlightsIntensity`, `p_ShadowsIntensity`, `p_EmissiveColor`,
/// `p_EmissiveScale`) by walking a `MaterialInstanceConstant` -> `Parent` -> `Material` chain
/// with child-overrides-parent precedence (**UNVERIFIED** in the running game).
pub fn resolve_creature_material_colors_from_material(
    pkgs: &[&Package],
    material_path: &str,
) -> Option<StoryCreatureMaterialColors> {
    let mut visited: DetSet<String> = DetSet::new();
    let mut current = material_path.to_string();
    let mut vectors: DetMap<String, [f32; 3]> = DetMap::new();
    let mut scalars: DetMap<String, f32> = DetMap::new();

    for _ in 0..MAX_MATERIAL_PARENT_DEPTH {
        let key = current.to_ascii_lowercase();
        if key.is_empty() || key == "none" || !visited.insert(key) {
            break;
        }
        let Some((pkg_idx, exp)) = find_export_by_path_and_classes(
            pkgs,
            &current,
            &["MaterialInstanceConstant", "Material"],
        ) else {
            break;
        };
        let pkg = pkgs[pkg_idx];
        let Some(cls) = export_class_leaf(pkg, exp) else {
            break;
        };
        let Ok(walked) = props::read_tagged(
            pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &MaterialArrayTyper,
        ) else {
            break;
        };

        if cls.eq_ignore_ascii_case("MaterialInstanceConstant") {
            let mut parent_path: Option<String> = None;
            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("Parent")
                    && let PropValue::Object(parent_ref) = entry.value
                    && parent_ref != 0
                    && let Ok(p) = pkg.path_of(parent_ref)
                {
                    parent_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("VectorParameterValues")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        if let PropValue::Struct { fields, .. } = item
                            && let Some(PropValue::Name(param_name)) =
                                find_struct_field(fields, "ParameterName")
                            && let Some(val) = find_struct_field(fields, "ParameterValue")
                            && let Some(rgb) = parse_linear_color_rgb(val)
                        {
                            vectors
                                .entry(param_name.to_ascii_lowercase())
                                .or_insert(rgb);
                        }
                    }
                } else if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        if let PropValue::Struct { fields, .. } = item
                            && let Some(PropValue::Name(param_name)) =
                                find_struct_field(fields, "ParameterName")
                            && let Some(PropValue::Float(v)) =
                                find_struct_field(fields, "ParameterValue")
                            && v.is_finite()
                        {
                            scalars
                                .entry(param_name.to_ascii_lowercase())
                                .or_insert(*v);
                        }
                    }
                }
            }
            if let Some(next_parent) = parent_path {
                current = next_parent;
                continue;
            }
            break;
        } else {
            // Base `Material`: read parameter defaults from surviving `Expressions` so inherited
            // `Master_Creature` zone colors not overridden in the child MIC still populate.
            for entry in &walked.entries {
                if entry.index != 0 || !entry.name.eq_ignore_ascii_case("Expressions") {
                    continue;
                }
                let PropValue::Array(items) = &entry.value else {
                    continue;
                };
                for item in items {
                    let PropValue::Object(expr_ref) = *item else {
                        continue;
                    };
                    if expr_ref <= 0 {
                        continue;
                    }
                    let Ok(expr_walked) = props::read_tagged(
                        pkg,
                        expr_ref,
                        SKELETAL_MESH_PROPERTY_OFFSET,
                        &props::NoArrayTypes,
                    ) else {
                        continue;
                    };
                    let mut param_name: Option<&str> = None;
                    let mut vec_default: Option<[f32; 3]> = None;
                    let mut scalar_default: Option<f32> = None;
                    for field in &expr_walked.entries {
                        if field.index != 0 {
                            continue;
                        }
                        if field.name.eq_ignore_ascii_case("ParameterName")
                            && let PropValue::Name(ref s) = field.value
                        {
                            param_name = Some(s.as_str());
                        } else if field.name.eq_ignore_ascii_case("DefaultValue") {
                            if let Some(rgb) = parse_linear_color_rgb(&field.value) {
                                vec_default = Some(rgb);
                            } else if let PropValue::Float(v) = field.value
                                && v.is_finite()
                            {
                                scalar_default = Some(v);
                            }
                        }
                    }
                    if let Some(name) = param_name {
                        let lower = name.to_ascii_lowercase();
                        if let Some(rgb) = vec_default {
                            vectors.entry(lower.clone()).or_insert(rgb);
                        }
                        if let Some(v) = scalar_default {
                            scalars.entry(lower).or_insert(v);
                        }
                    }
                }
            }
            break;
        }
    }

    const ZONE_KEYS: [&str; 14] = [
        "p_acolormidtone",
        "p_acolorhilight",
        "p_acolorhighlight",
        "p_acolorshadow",
        "p_bcolormidtone",
        "p_bcolorhilight",
        "p_bcolorhighlight",
        "p_bcolorshadow",
        "p_ccolormidtone",
        "p_ccolorhilight",
        "p_ccolorhighlight",
        "p_ccolorshadow",
        "p_colord",
        "p_dcolor",
    ];
    if !ZONE_KEYS.iter().any(|k| vectors.contains_key(*k)) {
        return None;
    }

    let get_vec = |names: &[&str], fallback: [f32; 3]| -> [f32; 3] {
        names
            .iter()
            .find_map(|n| vectors.get(*n).copied())
            .unwrap_or(fallback)
    };
    let get_scalar = |names: &[&str], lo: f32, hi: f32, fallback: f32| -> f32 {
        names
            .iter()
            .find_map(|n| scalars.get(*n).copied())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(lo, hi))
            .unwrap_or(fallback)
    };

    let d_color = get_vec(&["p_colord", "p_dcolor"], [1.0, 1.0, 1.0]);
    let midtone_a = get_vec(&["p_acolormidtone"], d_color);
    let hilight_a = get_vec(&["p_acolorhilight", "p_acolorhighlight"], midtone_a);
    let shadow_a = get_vec(&["p_acolorshadow"], midtone_a);
    let midtone_b = get_vec(&["p_bcolormidtone"], d_color);
    let hilight_b = get_vec(&["p_bcolorhilight", "p_bcolorhighlight"], midtone_b);
    let shadow_b = get_vec(&["p_bcolorshadow"], midtone_b);
    let midtone_c = get_vec(&["p_ccolormidtone"], d_color);
    let hilight_c = get_vec(&["p_ccolorhilight", "p_ccolorhighlight"], midtone_c);
    let shadow_c = get_vec(&["p_ccolorshadow"], midtone_c);
    let highlights_intensity = get_scalar(&["p_highlightsintensity"], 0.0, 16.0, 2.0);
    let shadows_intensity = get_scalar(&["p_shadowsintensity"], 0.0, 16.0, 2.0);
    let emissive_color = vectors
        .get("p_emissivecolor")
        .copied()
        .filter(|rgb| rgb.iter().any(|&c| c > 0.0));
    let emissive_scale = get_scalar(&["p_emissivescale"], 0.0, 64.0, 1.0);

    Some(StoryCreatureMaterialColors {
        d_color,
        midtone_a,
        hilight_a,
        shadow_a,
        midtone_b,
        hilight_b,
        shadow_b,
        midtone_c,
        hilight_c,
        shadow_c,
        highlights_intensity,
        shadows_intensity,
        emissive_color,
        emissive_scale,
    })
}

/// Orders `mesh.material_paths` by total triangle count in `mesh.mesh.sections` descending (tie-
/// broken by material slot index ascending), so multi-material NPCs (such as Hammerlock, whose
/// Head is slot 0 and Body is slot 1) prioritize their dominant body material first (**UNVERIFIED**).
fn ranked_mesh_material_paths<'a>(
    mesh: &'a NativeSkeletalMesh,
    material_overrides: &'a [&'a str],
) -> Vec<&'a str> {
    let mut tri_totals = vec![0usize; mesh.material_paths.len()];
    for section in &mesh.mesh.sections {
        if let Some(slot) = tri_totals.get_mut(section.material) {
            *slot = slot.saturating_add(section.triangle_count);
        }
    }
    let mut slot_order: Vec<usize> = (0..mesh.material_paths.len()).collect();
    slot_order.sort_by(|&a, &b| tri_totals[b].cmp(&tri_totals[a]).then_with(|| a.cmp(&b)));

    let mut out: Vec<&'a str> = Vec::new();
    let mut seen: DetSet<String> = DetSet::new();
    for &override_path in material_overrides {
        let trimmed = override_path.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("none")
            && seen.insert(trimmed.to_ascii_lowercase())
        {
            out.push(trimmed);
        }
    }
    for slot in slot_order {
        let p = mesh.material_paths[slot].as_str();
        if !p.is_empty() && !p.eq_ignore_ascii_case("none") && seen.insert(p.to_ascii_lowercase()) {
            out.push(p);
        }
    }
    out
}

fn decode_diffuse_rgba_with_cache(
    pkgs: &[&Package],
    tex_path: &str,
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Option<(u32, u32, Vec<u8>)> {
    let (tex_pkg_idx, tex_exp) = find_export_by_path_and_classes(pkgs, tex_path, &["Texture2D"])?;
    let key = (tex_pkg_idx, tex_exp);
    if let Some(cached) = tex_cache.get(&key) {
        return cached.clone();
    }
    let tfc_root = tfc_dir.unwrap_or_else(|| Path::new(""));
    let decoded = read_texture(
        pkgs[tex_pkg_idx],
        tex_exp,
        SKELETAL_MESH_PROPERTY_OFFSET,
        &props::NoArrayTypes,
        tfc_root,
    )
    .ok()
    .and_then(|asset| {
        asset
            .mips
            .into_iter()
            .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
            .map(|mip| (mip.width, mip.height, mip.rgba))
    });
    tex_cache.insert(key, decoded.clone());
    decoded
}

/// Resolves and decodes the primary diffuse `Texture2D` for `mesh` from `pkg` via its
/// `MaterialInstanceConstant` / `Material` chain and `ow-assets`'s [`read_texture`] + TFC
/// pipeline. Returns `None` cleanly if no diffuse texture is found or if TFC-streamed mips are
/// unavailable when `tfc_dir` is `None`.
pub fn extract_diffuse_for_skeletal_mesh(
    pkg: &Package,
    mesh: &NativeSkeletalMesh,
    tfc_dir: Option<&Path>,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut tex_cache = DetMap::new();
    extract_diffuse_for_skeletal_mesh_cached(&[pkg], mesh, &[], tfc_dir, &mut tex_cache)
}

/// Cross-package variant of [`extract_diffuse_for_skeletal_mesh`] supporting archetype-specific
/// material overrides and split map sublevels (for example `Glacial_Dynamic.upk` referencing
/// `Mati_ClapTrapBody` / `ClapTrap_Dif` stored in `Glacial_P.upk`).
pub fn extract_diffuse_for_skeletal_mesh_from_packages(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut tex_cache = DetMap::new();
    extract_diffuse_for_skeletal_mesh_cached(pkgs, mesh, material_overrides, tfc_dir, &mut tex_cache)
}

/// Returns `true` when `Texture2D` export `exp` in `pkg` explicitly declares `SRGB = false` and
/// is not a normal map (`CompressionSettings != TC_Normalmap` / `LODGroup != TEXTUREGROUP_WorldNormalMap`),
/// indicating a linear channel-packed mask/detail texture rather than a direct sRGB albedo map
/// (e.g. `Prop_Lootables_02.Textures.BullymongPile_Dif` on `Mat_BullymongPile`; **UNVERIFIED**).
fn texture_is_linear_non_normal(pkg: &Package, exp: i32) -> bool {
    let Ok(walked) = props::read_tagged(
        pkg,
        exp,
        SKELETAL_MESH_PROPERTY_OFFSET,
        &props::NoArrayTypes,
    ) else {
        return false;
    };
    let mut srgb_false = false;
    let mut is_normal = false;
    for entry in &walked.entries {
        if entry.index != 0 {
            continue;
        }
        if entry.name.eq_ignore_ascii_case("SRGB")
            && matches!(entry.value, PropValue::Bool(false))
        {
            srgb_false = true;
        } else if entry.name.eq_ignore_ascii_case("CompressionSettings")
            && let PropValue::Enum(ref e) = entry.value
            && e.to_ascii_lowercase().contains("normal")
        {
            is_normal = true;
        } else if entry.name.eq_ignore_ascii_case("LODGroup")
            && let PropValue::Enum(ref e) = entry.value
            && e.to_ascii_lowercase().contains("normal")
        {
            is_normal = true;
        }
    }
    srgb_false && !is_normal
}

fn is_snow_diffuse_tex_path(tex_path: &str) -> bool {
    let full = tex_path.to_ascii_lowercase();
    let leaf = path_leaf(tex_path).to_ascii_lowercase();
    if full.contains("skybox")
        || leaf.contains("cube")
        || leaf.contains("r2tex_")
        || leaf.contains("reflect")
        || leaf.contains("normal")
        || leaf.ends_with("_nrm")
        || leaf.contains("mask")
        || leaf.contains("flake")
        || leaf.contains("panner")
        || leaf.contains("dissipate")
    {
        return false;
    }
    leaf.contains("snow")
}

/// Finds a fallback exported snow diffuse `Texture2D` in `pkgs` when a base `Material`'s cooked
/// `FMaterialResource` references an imported snow texture (such as `Prop_Terrain.Textures.Snow_Dif`)
/// that is not itself exported inside `pkgs` (**UNVERIFIED** host fallback).
fn find_fallback_snow_diffuse_tex_path(pkgs: &[&Package], wanted_snow_path: &str) -> Option<String> {
    let wanted_outer = wanted_snow_path
        .split_once('.')
        .map(|(outer, _)| outer)
        .unwrap_or("");
    let mut best: Option<(u32, String)> = None;
    for &pkg in pkgs {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(pkg, exp).as_deref() != Some("Texture2D") {
                continue;
            }
            let Ok(path) = pkg.path_of(exp) else { continue };
            if !is_snow_diffuse_tex_path(&path) {
                continue;
            }
            let leaf = path_leaf(&path).to_ascii_lowercase();
            let same_outer = !wanted_outer.is_empty()
                && path
                    .split_once('.')
                    .is_some_and(|(o, _)| o.eq_ignore_ascii_case(wanted_outer));
            let score = if leaf == "snow_dif" {
                120
            } else if same_outer && leaf.contains("dirtysnow") {
                105
            } else if same_outer && leaf.ends_with("_dif") {
                100
            } else if leaf.contains("dirtysnow") {
                90
            } else if leaf.contains("snowdrift") && leaf.ends_with("_dif") {
                85
            } else if leaf.ends_with("_dif") {
                75
            } else {
                50
            };
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn f64_to_u8_rounded(v: f64) -> u8 {
    let scaled = if v.is_finite() {
        v.clamp(0.0, 1.0) * 255.0 + 0.5
    } else {
        0.0
    };
    ow_core::num::trunc_i32_f64(scaled).clamp(0, 255) as u8
}

fn linear_to_srgb_channel(c: f32) -> f64 {
    let cf = if c.is_finite() {
        f64::from(c).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if cf <= 0.0 {
        0.0
    } else {
        ow_core::num::pow_f64(cf, 1.0 / 2.2).clamp(0.0, 1.0)
    }
}

fn sample_rgba_bilinear_wrap(w: u32, h: u32, rgba: &[u8], u: f64, v: f64) -> [f64; 3] {
    if w == 0 || h == 0 || rgba.len() < (w as usize).saturating_mul(h as usize).saturating_mul(4) {
        return [0.5, 0.5, 0.5];
    }
    let wf = f64::from(w);
    let hf = f64::from(h);
    let fu = u.rem_euclid(1.0) * wf - 0.5;
    let fv = v.rem_euclid(1.0) * hf - 0.5;
    let x0_i = ow_core::num::trunc_i32_f64(fu.floor());
    let y0_i = ow_core::num::trunc_i32_f64(fv.floor());
    let tx = (fu - f64::from(x0_i)).clamp(0.0, 1.0);
    let ty = (fv - f64::from(y0_i)).clamp(0.0, 1.0);
    let wi = w as i32;
    let hi = h as i32;
    let x0 = x0_i.rem_euclid(wi) as usize;
    let y0 = y0_i.rem_euclid(hi) as usize;
    let x1 = (x0 + 1) % (w as usize);
    let y1 = (y0 + 1) % (h as usize);
    let stride = w as usize;
    let px = |x: usize, y: usize| -> [f64; 3] {
        let off = (y * stride + x) * 4;
        [
            f64::from(rgba[off]) / 255.0,
            f64::from(rgba[off + 1]) / 255.0,
            f64::from(rgba[off + 2]) / 255.0,
        ]
    };
    let c00 = px(x0, y0);
    let c10 = px(x1, y0);
    let c01 = px(x0, y1);
    let c11 = px(x1, y1);
    let mut out = [0.0f64; 3];
    for c in 0..3 {
        let top = c00[c] + (c10[c] - c00[c]) * tx;
        let bot = c01[c] + (c11[c] - c01[c]) * tx;
        out[c] = top + (bot - top) * ty;
    }
    out
}

fn separable_morph_1d(
    src: &[u8],
    dst: &mut [u8],
    w: usize,
    h: usize,
    radius: usize,
    horizontal: bool,
    dilate: bool,
) {
    if radius == 0 || w == 0 || h == 0 || dst.len() != src.len() {
        if dst.len() == src.len() {
            dst.copy_from_slice(src);
        }
        return;
    }
    if horizontal {
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(w - 1);
                let mut acc = src[row + x];
                if dilate {
                    for xx in x0..=x1 {
                        let v = src[row + xx];
                        if v > acc {
                            acc = v;
                        }
                    }
                } else {
                    for xx in x0..=x1 {
                        let v = src[row + xx];
                        if v < acc {
                            acc = v;
                        }
                    }
                }
                dst[row + x] = acc;
            }
        }
    } else {
        for x in 0..w {
            for y in 0..h {
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(h - 1);
                let mut acc = src[y * w + x];
                if dilate {
                    for yy in y0..=y1 {
                        let v = src[yy * w + x];
                        if v > acc {
                            acc = v;
                        }
                    }
                } else {
                    for yy in y0..=y1 {
                        let v = src[yy * w + x];
                        if v < acc {
                            acc = v;
                        }
                    }
                }
                dst[y * w + x] = acc;
            }
        }
    }
}

/// Composites a linear (`SRGB = false`) 3-channel mask/line-art base `Engine.Material` texture
/// (such as `Prop_Lootables_02.Textures.BullymongPile_Dif` on `Mat_BullymongPile`) with its
/// cooked surface (`FrozenLake`), snow-skirt (`Snow_Dif` / `DirtySnow_Dif`), and skull/bone
/// `MaterialExpressionVectorParameter` colors (`p_SkullColorA`, `p_SkullColorB`) into a single
/// sRGB RGBA8 diffuse texture (**UNVERIFIED** clean-room shader approximation; AI-assisted
/// (Antigravity / Gemini 4 Neon)).
///
/// Channel meanings observed read-only on `BullymongPile_Dif`:
/// - `R`: hand-drawn comic ink line-art and edge highlights centered at the histogram mode.
/// - `G`: localized embedded skull/bone shading (flat at histogram mode outside bone islands).
/// - `B`: primary-surface vs. snow-skirt blend mask (`255` = glacial ice, `0` = snow skirt).
pub fn composite_linear_masked_material_diffuse(
    mask_w: u32,
    mask_h: u32,
    mask_rgba: &[u8],
    primary_surface: Option<(u32, u32, &[u8])>,
    skirt_surface: Option<(u32, u32, &[u8])>,
    skull_color_a_linear: [f32; 3],
    skull_color_b_linear: [f32; 3],
) -> Option<(u32, u32, Vec<u8>)> {
    let w = usize::try_from(mask_w).ok()?;
    let h = usize::try_from(mask_h).ok()?;
    let pixel_count = w.checked_mul(h)?;
    let byte_len = pixel_count.checked_mul(4)?;
    if pixel_count == 0 || mask_rgba.len() != byte_len {
        return None;
    }

    // 1. Histogram modes give the neutral mid-tone of R (line-art) and G (flat non-bone background).
    let mut r_hist = [0usize; 256];
    let mut g_hist = [0usize; 256];
    for px in mask_rgba.chunks_exact(4) {
        r_hist[usize::from(px[0])] += 1;
        g_hist[usize::from(px[1])] += 1;
    }
    let r_mode = r_hist
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| *c)
        .map(|(i, _)| i as u8)
        .unwrap_or(107)
        .max(16);
    let g_mode = g_hist
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| *c)
        .map(|(i, _)| i as u8)
        .unwrap_or(142);

    // 2. Build a crisp localized bone/skull mask from `|G - g_mode| > 10` using morphological closing
    //    (dilate then erode) so mid-tone bone bands crossing `g_mode` stay filled without bleeding
    //    onto flat `G == g_mode` ice surfaces.
    let mut bone_seed: Vec<u8> = Vec::new();
    bone_seed.try_reserve_exact(pixel_count).ok()?;
    bone_seed.resize(pixel_count, 0);
    let mut any_bone = false;
    for (i, px) in mask_rgba.chunks_exact(4).enumerate() {
        let dev = px[1].abs_diff(g_mode);
        if dev > 10 {
            if let Some(slot) = bone_seed.get_mut(i) {
                *slot = 255;
            }
            any_bone = true;
        }
    }
    let bone_mask = if any_bone {
        let dilate_r = (w.max(h) / 96).clamp(1, 10);
        let erode_r = dilate_r.saturating_sub(1);
        let mut tmp_a: Vec<u8> = Vec::new();
        tmp_a.try_reserve_exact(pixel_count).ok()?;
        tmp_a.resize(pixel_count, 0);
        let mut tmp_b: Vec<u8> = Vec::new();
        tmp_b.try_reserve_exact(pixel_count).ok()?;
        tmp_b.resize(pixel_count, 0);
        separable_morph_1d(&bone_seed, &mut tmp_a, w, h, dilate_r, true, true);
        separable_morph_1d(&tmp_a, &mut tmp_b, w, h, dilate_r, false, true);
        if erode_r > 0 {
            separable_morph_1d(&tmp_b, &mut tmp_a, w, h, erode_r, true, false);
            separable_morph_1d(&tmp_a, &mut tmp_b, w, h, erode_r, false, false);
        }
        tmp_b
    } else {
        bone_seed
    };

    let skull_a_srgb = [
        linear_to_srgb_channel(skull_color_a_linear[0]),
        linear_to_srgb_channel(skull_color_a_linear[1]),
        linear_to_srgb_channel(skull_color_a_linear[2]),
    ];
    let skull_b_srgb = [
        linear_to_srgb_channel(skull_color_b_linear[0]),
        linear_to_srgb_channel(skull_color_b_linear[1]),
        linear_to_srgb_channel(skull_color_b_linear[2]),
    ];

    // Tile scale (2x) and glacial-ice / Arctic-snow lift heuristics (**UNVERIFIED** host calibration).
    const SURFACE_TILE_REPEAT: f64 = 2.0;
    const ICE_FROST_TINT: [f64; 3] = [0.78, 0.85, 0.90];
    const ICE_FROST_LIFT: f64 = 0.24;
    const SNOW_CLEAN_TINT: [f64; 3] = [0.91, 0.94, 0.97];
    const SNOW_CLEAN_LIFT: f64 = 0.36;
    const FALLBACK_ICE_SRGB: [f64; 3] = [0.58, 0.68, 0.74];
    const FALLBACK_SNOW_SRGB: [f64; 3] = [0.86, 0.90, 0.94];

    let wf = w as f64;
    let hf = h as f64;
    let r_mode_f = f64::from(r_mode);
    let r_hi_span = f64::from(255u8.saturating_sub(r_mode).max(1));

    let mut out = Vec::new();
    out.try_reserve_exact(byte_len).ok()?;
    for y in 0..h {
        let v = (y as f64 + 0.5) / hf;
        let vt = v * SURFACE_TILE_REPEAT;
        for x in 0..w {
            let idx = y * w + x;
            let off = idx * 4;
            let r_u8 = mask_rgba[off];
            let g_u8 = mask_rgba[off + 1];
            let b_u8 = mask_rgba[off + 2];
            let u = (x as f64 + 0.5) / wf;
            let ut = u * SURFACE_TILE_REPEAT;

            let ice_raw = match primary_surface {
                Some((sw, sh, srgba)) => sample_rgba_bilinear_wrap(sw, sh, srgba, ut, vt),
                None => FALLBACK_ICE_SRGB,
            };
            let snow_raw = match skirt_surface {
                Some((sw, sh, srgba)) => sample_rgba_bilinear_wrap(sw, sh, srgba, ut, vt),
                None => FALLBACK_SNOW_SRGB,
            };

            let ice_mask = f64::from(b_u8) / 255.0;
            let bone_w = if bone_mask[idx] > 0 { 1.0 } else { 0.0 };
            let bone_shade = (f64::from(g_u8) / 216.0).clamp(0.0, 1.0);

            let mut rgb = [0.0f64; 3];
            for c in 0..3 {
                let ice_c = ice_raw[c] + (ICE_FROST_TINT[c] - ice_raw[c]) * ICE_FROST_LIFT;
                let snow_c = snow_raw[c] + (SNOW_CLEAN_TINT[c] - snow_raw[c]) * SNOW_CLEAN_LIFT;
                let mut base = snow_c + (ice_c - snow_c) * ice_mask;
                if bone_w > 0.0 {
                    let bone_c = skull_b_srgb[c] + (skull_a_srgb[c] - skull_b_srgb[c]) * bone_shade;
                    base = base + (bone_c - base) * bone_w;
                }
                // Apply hand-drawn comic ink cracks (R < r_mode) and frosted edge highlights (R > r_mode).
                rgb[c] = if r_u8 <= r_mode {
                    let t = f64::from(r_u8) / r_mode_f;
                    base * (0.16 + 0.84 * t)
                } else {
                    let hi = f64::from(r_u8 - r_mode) / r_hi_span;
                    base + (1.0 - base) * (hi * 0.52)
                };
            }

            out.push(f64_to_u8_rounded(rgb[0]));
            out.push(f64_to_u8_rounded(rgb[1]));
            out.push(f64_to_u8_rounded(rgb[2]));
            out.push(255);
        }
    }

    Some((mask_w, mask_h, out))
}

/// Attempts to composite a linear (`SRGB = false`) multi-texture base `Engine.Material` (such as
/// `Prop_Lootables_02.Materials.Mat_BullymongPile`, whose `BullymongPile_Dif` is a linear 3-channel
/// mask paired with cooked `FrozenLake`, `Snow_Dif`, and `p_SkullColorA`/`p_SkullColorB`). Returns
/// `None` for normal sRGB materials so callers fall through to direct diffuse decoding.
fn try_composite_linear_base_material_diffuse(
    pkgs: &[&Package],
    material_path: &str,
    primary_tex_path: &str,
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Option<(u32, u32, Vec<u8>)> {
    let (tex_pkg_idx, tex_exp) =
        find_export_by_path_and_classes(pkgs, primary_tex_path, &["Texture2D"])?;
    if !texture_is_linear_non_normal(pkgs[tex_pkg_idx], tex_exp) {
        return None;
    }

    // Walk MIC parent chain (if any) down to the base `Engine.Material`.
    let mut visited: DetSet<String> = DetSet::new();
    let mut current = material_path.to_string();
    let mut base_mat = None;
    for _ in 0..MAX_MATERIAL_PARENT_DEPTH {
        let key = current.to_ascii_lowercase();
        if key.is_empty() || key == "none" || !visited.insert(key) {
            break;
        }
        let Some((pkg_idx, exp)) = find_export_by_path_and_classes(
            pkgs,
            &current,
            &["MaterialInstanceConstant", "Material"],
        ) else {
            break;
        };
        let pkg = pkgs[pkg_idx];
        let cls = export_class_leaf(pkg, exp)?;
        let Ok(walked) = props::read_tagged(
            pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &MaterialArrayTyper,
        ) else {
            break;
        };
        if cls.eq_ignore_ascii_case("MaterialInstanceConstant") {
            let next_parent = walked.entries.iter().find_map(|entry| {
                if entry.index == 0
                    && entry.name.eq_ignore_ascii_case("Parent")
                    && let PropValue::Object(parent_ref) = entry.value
                    && parent_ref != 0
                {
                    pkg.path_of(parent_ref).ok()
                } else {
                    None
                }
            });
            match next_parent {
                Some(p) => current = p,
                None => break,
            }
        } else {
            base_mat = Some((pkg_idx, exp, walked));
            break;
        }
    }
    let (mat_pkg_idx, mat_exp, walked) = base_mat?;
    let mat_pkg = pkgs[mat_pkg_idx];

    // Inspect cooked `FMaterialResource` texture references for secondary surface & snow textures.
    let cooked_refs = cooked_material_texture_paths(mat_pkg, mat_exp, walked.end);
    let primary_leaf = path_leaf(primary_tex_path);
    let mut surface_tex_path: Option<String> = None;
    let mut snow_tex_path: Option<String> = None;
    for ref_path in cooked_refs {
        if ref_path.eq_ignore_ascii_case(primary_tex_path)
            || path_leaf(&ref_path).eq_ignore_ascii_case(primary_leaf)
        {
            continue;
        }
        if diffuse_tex_path_priority(&ref_path).is_none() {
            continue;
        }
        if is_snow_diffuse_tex_path(&ref_path) {
            if snow_tex_path.is_none() {
                snow_tex_path = Some(ref_path);
            }
        } else if surface_tex_path.is_none() {
            surface_tex_path = Some(ref_path);
        }
    }

    // Read vector parameter defaults (`p_SkullColorA`, `p_SkullColorB`) from surviving `Expressions`.
    let mut skull_a: Option<[f32; 3]> = None;
    let mut skull_b: Option<[f32; 3]> = None;
    for entry in &walked.entries {
        if entry.index != 0 || !entry.name.eq_ignore_ascii_case("Expressions") {
            continue;
        }
        let PropValue::Array(items) = &entry.value else {
            continue;
        };
        for item in items {
            let PropValue::Object(expr_ref) = *item else {
                continue;
            };
            if expr_ref <= 0 {
                continue;
            }
            let Ok(expr_walked) = props::read_tagged(
                mat_pkg,
                expr_ref,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &props::NoArrayTypes,
            ) else {
                continue;
            };
            let mut param_name: Option<&str> = None;
            let mut vec_val: Option<[f32; 3]> = None;
            for field in &expr_walked.entries {
                if field.index != 0 {
                    continue;
                }
                if field.name.eq_ignore_ascii_case("ParameterName")
                    && let PropValue::Name(ref s) = field.value
                {
                    param_name = Some(s.as_str());
                } else if field.name.eq_ignore_ascii_case("DefaultValue")
                    && let Some(rgb) = parse_linear_color_rgb(&field.value)
                {
                    vec_val = Some(rgb);
                }
            }
            if let (Some(name), Some(rgb)) = (param_name, vec_val) {
                if name.eq_ignore_ascii_case("p_SkullColorA") {
                    skull_a = Some(rgb);
                } else if name.eq_ignore_ascii_case("p_SkullColorB") {
                    skull_b = Some(rgb);
                }
            }
        }
    }

    // Only composite when the material genuinely pairs the linear mask with secondary surface/snow
    // textures or skull parameters (leaving single-texture linear assets untouched).
    if surface_tex_path.is_none()
        && snow_tex_path.is_none()
        && skull_a.is_none()
        && skull_b.is_none()
    {
        return None;
    }

    let (mw, mh, mask_rgba) =
        decode_diffuse_rgba_with_cache(pkgs, primary_tex_path, tfc_dir, tex_cache)?;
    let primary_surface = surface_tex_path
        .as_deref()
        .and_then(|p| decode_diffuse_rgba_with_cache(pkgs, p, tfc_dir, tex_cache));
    let skirt_surface = snow_tex_path.as_deref().and_then(|p| {
        decode_diffuse_rgba_with_cache(pkgs, p, tfc_dir, tex_cache).or_else(|| {
            let fallback = find_fallback_snow_diffuse_tex_path(pkgs, p)?;
            decode_diffuse_rgba_with_cache(pkgs, &fallback, tfc_dir, tex_cache)
        })
    });

    composite_linear_masked_material_diffuse(
        mw,
        mh,
        &mask_rgba,
        primary_surface.as_ref().map(|(w, h, b)| (*w, *h, b.as_slice())),
        skirt_surface.as_ref().map(|(w, h, b)| (*w, *h, b.as_slice())),
        skull_a.unwrap_or([0.453, 0.406, 0.368]),
        skull_b.unwrap_or([0.023, 0.044, 0.044]),
    )
}

fn decode_material_diffuse_rgba_with_cache(
    pkgs: &[&Package],
    mat_path: &str,
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Option<(u32, u32, Vec<u8>)> {
    let tex_path = resolve_diffuse_texture_path_from_material(pkgs, mat_path)?;
    if let Some(composited) =
        try_composite_linear_base_material_diffuse(pkgs, mat_path, &tex_path, tfc_dir, tex_cache)
    {
        return Some(composited);
    }
    decode_diffuse_rgba_with_cache(pkgs, &tex_path, tfc_dir, tex_cache)
}

fn extract_diffuse_for_skeletal_mesh_cached(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Option<(u32, u32, Vec<u8>)> {
    let candidates = ranked_mesh_material_paths(mesh, material_overrides);
    for mat_path in candidates {
        if let Some(rgba) = decode_material_diffuse_rgba_with_cache(pkgs, mat_path, tfc_dir, tex_cache)
        {
            return Some(rgba);
        }
    }
    None
}

fn mat_path_is_head_or_face(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("head") || lower.contains("face")
}

fn mat_path_is_body(path: &str) -> bool {
    path.to_ascii_lowercase().contains("body")
}

fn mat_path_is_secondary_detail(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("head")
        || lower.contains("face")
        || lower.contains("hair")
        || lower.contains("eye")
        || lower.contains("glass")
        || lower.contains("lens")
        || lower.contains("hat")
        || lower.contains("helmet")
        || lower.contains("mask")
        || lower.contains("beard")
        || lower.contains("teeth")
        || lower.contains("gear")
        || lower.contains("acc")
}

/// Builds the ordered material-path candidates to resolve for material slot `slot_idx` of `mesh`,
/// pairing head/face or body overrides with matching slots on multi-material characters while
/// preferring all overrides on single-slot meshes (host heuristic, **UNVERIFIED**).
fn slot_material_candidates<'a>(
    slot_paths: &'a [String],
    slot_idx: usize,
    dominant_slot: usize,
    material_overrides: &'a [&'a str],
) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    let mut seen: DetSet<String> = DetSet::new();
    let mut push_unique = |raw: &'a str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("none")
            && seen.insert(trimmed.to_ascii_lowercase())
        {
            out.push(trimmed);
        }
    };

    let slot_path = slot_paths[slot_idx].as_str();
    if slot_paths.len() <= 1 {
        for &ov in material_overrides {
            push_unique(ov);
        }
        push_unique(slot_path);
        return out;
    }

    if mat_path_is_head_or_face(slot_path) {
        for &ov in material_overrides {
            if mat_path_is_head_or_face(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else if mat_path_is_body(slot_path) {
        for &ov in material_overrides {
            if mat_path_is_body(ov) {
                push_unique(ov);
            }
        }
        for &ov in material_overrides {
            if !mat_path_is_head_or_face(ov) && !mat_path_is_body(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else if slot_idx == dominant_slot && !mat_path_is_secondary_detail(slot_path) {
        for &ov in material_overrides {
            if !mat_path_is_head_or_face(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else {
        push_unique(slot_path);
    }
    out
}

/// Resolves and decodes one optional RGBA8 diffuse texture per material slot of `mesh` (parallel
/// to `mesh.material_paths` / `mesh.mesh.materials`), reusing `tex_cache` so shared `Texture2D`
/// exports are decoded at most once (AI-assisted (Antigravity / Gemini 4 Neon); slot-role
/// override matching is **UNVERIFIED** in the running game).
fn extract_material_diffuses_for_skeletal_mesh_cached(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    let slot_paths: &[String] = if !mesh.material_paths.is_empty() {
        &mesh.material_paths
    } else {
        &mesh.mesh.materials
    };
    if slot_paths.is_empty() {
        return Vec::new();
    }

    let mut tri_totals = vec![0usize; slot_paths.len()];
    for section in &mesh.mesh.sections {
        if let Some(total) = tri_totals.get_mut(section.material) {
            *total = total.saturating_add(section.triangle_count);
        }
    }
    let dominant_slot = (0..slot_paths.len())
        .max_by(|&a, &b| tri_totals[a].cmp(&tri_totals[b]).then_with(|| b.cmp(&a)))
        .unwrap_or(0);

    let mut result = Vec::with_capacity(slot_paths.len());
    for slot_idx in 0..slot_paths.len() {
        let candidates =
            slot_material_candidates(slot_paths, slot_idx, dominant_slot, material_overrides);
        let mut resolved = None;
        for mat_path in candidates {
            if let Some(rgba) =
                decode_material_diffuse_rgba_with_cache(pkgs, mat_path, tfc_dir, tex_cache)
            {
                resolved = Some(rgba);
                break;
            }
        }
        result.push(resolved);
    }
    result
}

/// Cross-package helper returning per-material-slot decoded RGBA8 diffuse textures parallel to
/// `mesh.mesh.materials` (one optional texture per slot; **UNVERIFIED** slot-role matching).
pub fn extract_material_diffuses_for_skeletal_mesh_from_packages(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    let mut tex_cache = DetMap::new();
    extract_material_diffuses_for_skeletal_mesh_cached(
        pkgs,
        mesh,
        material_overrides,
        tfc_dir,
        &mut tex_cache,
    )
}

fn extract_material_textures_for_skeletal_mesh_cached(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
    resolver: fn(&[&Package], &str) -> Option<String>,
) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    let slot_paths: &[String] = if !mesh.material_paths.is_empty() {
        &mesh.material_paths
    } else {
        &mesh.mesh.materials
    };
    if slot_paths.is_empty() {
        return Vec::new();
    }

    let mut tri_totals = vec![0usize; slot_paths.len()];
    for section in &mesh.mesh.sections {
        if let Some(total) = tri_totals.get_mut(section.material) {
            *total = total.saturating_add(section.triangle_count);
        }
    }
    let dominant_slot = (0..slot_paths.len())
        .max_by(|&a, &b| tri_totals[a].cmp(&tri_totals[b]).then_with(|| b.cmp(&a)))
        .unwrap_or(0);

    let mut result = Vec::with_capacity(slot_paths.len());
    for slot_idx in 0..slot_paths.len() {
        let candidates =
            slot_material_candidates(slot_paths, slot_idx, dominant_slot, material_overrides);
        let mut resolved = None;
        for mat_path in candidates {
            let Some(tex_path) = resolver(pkgs, mat_path) else {
                continue;
            };
            if let Some(rgba) = decode_diffuse_rgba_with_cache(pkgs, &tex_path, tfc_dir, tex_cache)
            {
                resolved = Some(rgba);
                break;
            }
        }
        result.push(resolved);
    }
    result
}

/// Cross-package helper returning per-material-slot decoded RGBA8 tangent-space normal maps
/// parallel to `mesh.mesh.materials` (`p_Normal` on `MaterialInstanceConstant`, or cooked
/// `FMaterialResource` / sibling `*_Nrm` on base `Material`; **UNVERIFIED** slot-role matching).
pub fn extract_material_normals_for_skeletal_mesh_from_packages(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
    tfc_dir: Option<&Path>,
) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    let mut tex_cache = DetMap::new();
    extract_material_textures_for_skeletal_mesh_cached(
        pkgs,
        mesh,
        material_overrides,
        tfc_dir,
        &mut tex_cache,
        resolve_normal_texture_path_from_material,
    )
}

fn extract_material_creature_colors_for_skeletal_mesh(
    pkgs: &[&Package],
    mesh: &NativeSkeletalMesh,
    material_overrides: &[&str],
) -> Vec<Option<StoryCreatureMaterialColors>> {
    let slot_paths: &[String] = if !mesh.material_paths.is_empty() {
        &mesh.material_paths
    } else {
        &mesh.mesh.materials
    };
    if slot_paths.is_empty() {
        return Vec::new();
    }

    let mut tri_totals = vec![0usize; slot_paths.len()];
    for section in &mesh.mesh.sections {
        if let Some(total) = tri_totals.get_mut(section.material) {
            *total = total.saturating_add(section.triangle_count);
        }
    }
    let dominant_slot = (0..slot_paths.len())
        .max_by(|&a, &b| tri_totals[a].cmp(&tri_totals[b]).then_with(|| b.cmp(&a)))
        .unwrap_or(0);

    let mut result = Vec::with_capacity(slot_paths.len());
    for slot_idx in 0..slot_paths.len() {
        let candidates =
            slot_material_candidates(slot_paths, slot_idx, dominant_slot, material_overrides);
        let mut resolved = None;
        for mat_path in candidates {
            if let Some(colors) = resolve_creature_material_colors_from_material(pkgs, mat_path) {
                resolved = Some(colors);
                break;
            }
        }
        result.push(resolved);
    }
    result
}

/// Applies [`crimson_raider_resistance_body_palette`] to body material slots of a
/// [`StoryActorArchetype::ResistanceFighter`] mesh while preserving cooked head/face slot colors
/// (**UNVERIFIED** host Crimson Raider red/charcoal `Master_NPC` palette override).
fn apply_resistance_fighter_body_palette(
    mesh: &NativeSkeletalMesh,
    slot_colors: &mut Vec<Option<StoryCreatureMaterialColors>>,
) {
    let slot_paths: &[String] = if !mesh.material_paths.is_empty() {
        &mesh.material_paths
    } else {
        &mesh.mesh.materials
    };
    if slot_paths.is_empty() {
        return;
    }
    if slot_colors.len() < slot_paths.len() {
        slot_colors.resize(slot_paths.len(), None);
    }
    let palette = crimson_raider_resistance_body_palette();
    let mut applied_any = false;
    for (idx, path) in slot_paths.iter().enumerate() {
        if mat_path_is_body(path) && !mat_path_is_head_or_face(path) {
            slot_colors[idx] = Some(palette.clone());
            applied_any = true;
        }
    }
    if !applied_any {
        let mut tri_totals = vec![0usize; slot_paths.len()];
        for section in &mesh.mesh.sections {
            if let Some(total) = tri_totals.get_mut(section.material) {
                *total = total.saturating_add(section.triangle_count);
            }
        }
        let dominant_non_head = (0..slot_paths.len())
            .filter(|&i| !mat_path_is_head_or_face(&slot_paths[i]))
            .max_by(|&a, &b| tri_totals[a].cmp(&tri_totals[b]).then_with(|| b.cmp(&a)));
        if let Some(slot_idx) = dominant_non_head {
            slot_colors[slot_idx] = Some(palette);
        }
    }
}

/// Finds `AnimSet` exports in `pkgs` matching `hints`, or falls back to any `AnimSet` export in
/// `pkgs` whose `TrackBoneNames` shares at least one bone name with `mesh`.
fn discover_candidate_anim_sets(
    pkgs: &[&Package],
    hints: &[&str],
    mesh: &SkeletalMesh,
) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut seen: DetSet<(usize, String)> = DetSet::new();

    // Pass 1: hinted AnimSets in priority order across packages.
    // Match exact full paths first for each hint so shared leaf names such as `Gestures`
    // (`Anim_Generic_NPC.Gestures`, `Anim_Lilith.Gestures`, `Anim_Tannis.Gestures`) never bind
    // another character's AnimSet before the character's own hinted path.
    for &hint in hints {
        let hint_leaf = path_leaf(hint);
        let mut matched_exact = false;
        for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if export_class_leaf(pkg, exp).as_deref() != Some("AnimSet") {
                    continue;
                }
                let Ok(path) = pkg.path_of(exp) else { continue };
                if path.eq_ignore_ascii_case(hint) {
                    matched_exact = true;
                    let key = (pkg_idx, path.to_ascii_lowercase());
                    if seen.insert(key) {
                        out.push((pkg_idx, path));
                    }
                }
            }
        }
        if matched_exact {
            continue;
        }
        for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if export_class_leaf(pkg, exp).as_deref() != Some("AnimSet") {
                    continue;
                }
                let Ok(path) = pkg.path_of(exp) else { continue };
                if path_leaf(&path).eq_ignore_ascii_case(hint_leaf) {
                    let key = (pkg_idx, path.to_ascii_lowercase());
                    if seen.insert(key) {
                        out.push((pkg_idx, path));
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }

    // Pass 2 (fallback for synthetic or unhinted packages): any AnimSet sharing at least one bone
    // name (ASCII case-insensitive) with `mesh.bones`.
    let mesh_bones: DetSet<String> = mesh
        .bones
        .iter()
        .map(|b| b.name.to_ascii_lowercase())
        .collect();
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(pkg, exp).as_deref() != Some("AnimSet") {
                continue;
            }
            let Ok(walked) = props::read_tagged(
                pkg,
                exp,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &AnimSetTrackTyper,
            ) else {
                continue;
            };
            let shares_bone = walked.entries.iter().any(|e| {
                e.index == 0
                    && e.name.eq_ignore_ascii_case("TrackBoneNames")
                    && matches!(
                        &e.value,
                        PropValue::Array(items)
                            if items.iter().any(|it| matches!(
                                it,
                                PropValue::Name(name) if mesh_bones.contains(&name.to_ascii_lowercase())
                            ))
                    )
            });
            if shares_bone && let Ok(path) = pkg.path_of(exp) {
                let key = (pkg_idx, path.to_ascii_lowercase());
                if seen.insert(key) {
                    out.push((pkg_idx, path));
                }
            }
        }
    }
    out
}

/// Only accept a dedicated title sequence from the requested set. An unrelated shot
/// or attack in the same set is not a fallback for a missing title track.
fn title_card_candidate(set: &str, name: &str, hints: &[&str]) -> bool {
    let lower_leaf = path_leaf(set).to_ascii_lowercase();
    let Some(subject) = lower_leaf.strip_prefix("anim_") else {
        return false;
    };
    if subject.is_empty() || !hints.iter().any(|hint| hint.eq_ignore_ascii_case(set)) {
        return false;
    }
    let lower_name = name.to_ascii_lowercase();
    // Accept both `TitleCard_<subject>` prefixes (e.g. `Titlecard_Knuckledragger`) and
    // cooked `<subject>_Titlecard` suffixes (e.g. `BoomBoom_Titlecard`, `LittleBoom_Titlecard`,
    // `Flynt_Titlecard`, `Hammerlock_Titlecard`; UNVERIFIED host classification).
    let Some(clip_subject) = lower_name
        .strip_prefix("titlecard_")
        .or_else(|| lower_name.strip_suffix("_titlecard"))
    else {
        return false;
    };
    if clip_subject.is_empty() {
        return false;
    }
    if clip_subject == subject {
        return true;
    }
    // Map-scoped or shared actor AnimSets (e.g. `Anim_Glacial.Anim_Glacial_Claptrap` or
    // `Anim_SouthernShelf.Anim_Claptrap`) can carry co-starring boss title cards
    // (e.g. `Titlecard_Knuckledragger_Claptrap`) whose trailing actor token matches the set's
    // actor token (`claptrap`).
    let set_actor = subject.rsplit_once('_').map_or(subject, |(_, actor)| actor);
    if let Some((_, clip_actor)) = clip_subject.rsplit_once('_')
        && !set_actor.is_empty()
        && set_actor == clip_actor
    {
        return true;
    }
    // Shared boss sets whose single subject token is a root or doubled name (e.g.
    // `Anim_BoomBoom` carrying `LittleBoom_Titlecard`) match `<prefix><root>_titlecard`
    // without admitting unrelated subjects.
    if subject.is_ascii() && !subject.contains('_') && !clip_subject.contains('_') {
        if subject.len() >= 3 && clip_subject.ends_with(subject) {
            return true;
        }
        let half = subject.len() / 2;
        if subject.len() >= 6
            && subject.len().is_multiple_of(2)
            && subject[..half] == subject[half..]
            && clip_subject.ends_with(&subject[..half])
        {
            return true;
        }
    }
    false
}

/// Matches the cooked Windshear Waste Eye-Rip ambush (`InterpData_11`) clips to their dedicated
/// [`StoryAnimRole::EyeRip`] (Knuckle Dragger) and [`StoryAnimRole::EyeRipVictim`] (Claptrap)
/// roles without admitting unrelated sets (`UNVERIFIED` host classification).
fn eye_rip_candidate(set: &str, name: &str, hints: &[&str]) -> Option<StoryAnimRole> {
    if !hints.iter().any(|hint| hint.eq_ignore_ascii_case(set)) {
        return None;
    }
    let lower_leaf = path_leaf(set).to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    if lower_name == "titlecard_knuckledragger" && lower_leaf == "anim_knuckledragger" {
        return Some(StoryAnimRole::EyeRip);
    }
    if lower_name == "titlecard_knuckledragger_claptrap" && lower_leaf.ends_with("claptrap") {
        return Some(StoryAnimRole::EyeRipVictim);
    }
    None
}

/// Matches Knuckle Dragger's cooked Frostbite Crevasse Arena Boss Title Card (`InterpData_1`,
/// `Anim_Glacial.Anim_Knuckledragger.Shot_1`, 311 frames / `10.3667 s`) without admitting generic
/// `Shot_1` clips from other AnimSets (`UNVERIFIED` host classification).
fn arena_boss_shot_candidate(set: &str, name: &str, hints: &[&str]) -> bool {
    set.eq_ignore_ascii_case("anim_glacial.anim_knuckledragger")
        && hints.iter().any(|hint| hint.eq_ignore_ascii_case(set))
        && name.eq_ignore_ascii_case("shot_1")
}

struct AnimSeqNotifyTyper;

impl ArrayTyper for AnimSeqNotifyTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("Notifies") {
            Some(ElementType::Struct("AnimNotifyEvent".into()))
        } else {
            None
        }
    }
}

struct AnimSetSeqRefTyper;

impl ArrayTyper for AnimSetSeqRefTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("Sequences") {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

/// Extracts cooked `AnimNotify_AkEvent` entries from one `AnimSequence` export (`1`-based
/// `seq_export_idx`) in `pkg` with strict finite/bounds validation, sorted ascending by
/// `(time_sec, event_name, bone_name)` (**UNVERIFIED** in the running game).
pub fn extract_anim_sequence_ak_notifies(
    pkg: &Package,
    seq_export_idx: usize,
) -> Vec<StoryAnimNotifyAkEvent> {
    if seq_export_idx == 0 || seq_export_idx > pkg.exports.len() {
        return Vec::new();
    }
    let exp_i32 = match i32::try_from(seq_export_idx) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Ok(walked) = props::read_tagged(
        pkg,
        exp_i32,
        crate::anim_seq::ANIM_PROPERTY_OFFSET,
        &AnimSeqNotifyTyper,
    ) else {
        return Vec::new();
    };
    let seq_length = walked.entries.iter().find_map(|e| {
        if e.index == 0
            && e.name.eq_ignore_ascii_case("SequenceLength")
            && let PropValue::Float(len) = e.value
            && len.is_finite()
            && len > 0.0
        {
            Some(len)
        } else {
            None
        }
    });
    let max_time = seq_length
        .map(|len| (len + 0.1).min(MAX_ANIM_NOTIFY_TIME_SEC))
        .unwrap_or(MAX_ANIM_NOTIFY_TIME_SEC);
    let Some(PropEntry {
        value: PropValue::Array(items),
        ..
    }) = walked
        .entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case("Notifies"))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(MAX_ANIM_NOTIFIES_PER_SEQUENCE) {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let mut time_sec = 0.0f32;
        let mut time_valid = true;
        let mut notify_ref: i32 = 0;
        for f in fields {
            if f.name.eq_ignore_ascii_case("Time") {
                if let PropValue::Float(t) = f.value {
                    if t.is_finite() && t >= 0.0 && t <= max_time {
                        time_sec = t;
                    } else {
                        time_valid = false;
                    }
                } else {
                    time_valid = false;
                }
            } else if f.name.eq_ignore_ascii_case("Notify")
                && let PropValue::Object(r) = f.value
            {
                notify_ref = r;
            }
        }
        if !time_valid || notify_ref <= 0 {
            continue;
        }
        let Ok(notify_exp) = pkg.object(notify_ref) else {
            continue;
        };
        let Ok(notify_cls) = pkg.path_of(notify_exp.class) else {
            continue;
        };
        let cls_leaf = path_leaf(&notify_cls);
        if !cls_leaf.eq_ignore_ascii_case("AnimNotify_AkEvent")
            && !cls_leaf.to_ascii_lowercase().contains("animnotify_akevent")
        {
            continue;
        }
        let Ok(notify_props) = props::read_tagged(
            pkg,
            notify_ref,
            crate::anim_seq::ANIM_PROPERTY_OFFSET,
            &props::NoArrayTypes,
        ) else {
            continue;
        };
        let mut ak_ref: i32 = 0;
        let mut bone_name: Option<String> = None;
        for np in &notify_props.entries {
            if np.index != 0 {
                continue;
            }
            if np.name.eq_ignore_ascii_case("AkEvent")
                && let PropValue::Object(r) = np.value
            {
                ak_ref = r;
            } else if np.name.eq_ignore_ascii_case("BoneName")
                && let PropValue::Name(ref b) = np.value
            {
                let trimmed = b.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    bone_name = Some(trimmed.to_string());
                }
            }
        }
        if ak_ref == 0 {
            continue;
        }
        let Ok(event_path) = pkg.path_of(ak_ref) else {
            continue;
        };
        let event_name = path_leaf(&event_path).to_string();
        if let Some(ev) = StoryAnimNotifyAkEvent::new(time_sec, event_name, event_path, bone_name) {
            out.push(ev);
        }
    }
    out.sort_by(|a, b| {
        a.time_sec
            .total_cmp(&b.time_sec)
            .then_with(|| a.event_name.cmp(&b.event_name))
            .then_with(|| a.bone_name.cmp(&b.bone_name))
    });
    out
}

/// Extracts cooked `AnimNotify_AkEvent` entries for every `AnimSequence` inside `anim_set_path`
/// in `pkg`, keyed by lowercase `SequenceName` (**UNVERIFIED** in the running game).
pub fn extract_anim_set_ak_notifies(
    pkg: &Package,
    anim_set_path: &str,
) -> DetMap<String, Vec<StoryAnimNotifyAkEvent>> {
    let mut out = DetMap::new();
    let needle = anim_set_path.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return out;
    }
    let mut anim_set_exp: Option<i32> = None;
    for idx in 1..=pkg.exports.len() {
        let Ok(exp_i32) = i32::try_from(idx) else {
            continue;
        };
        let Ok(obj) = pkg.object(exp_i32) else {
            continue;
        };
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        if !path_leaf(&cls).eq_ignore_ascii_case("AnimSet") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp_i32) else {
            continue;
        };
        if path.eq_ignore_ascii_case(&needle) || path_leaf(&path).eq_ignore_ascii_case(&needle) {
            anim_set_exp = Some(exp_i32);
            break;
        }
    }
    let Some(set_exp) = anim_set_exp else {
        return out;
    };
    let Ok(walked) = props::read_tagged(
        pkg,
        set_exp,
        crate::anim_seq::ANIM_PROPERTY_OFFSET,
        &AnimSetSeqRefTyper,
    ) else {
        return out;
    };
    let Some(PropEntry {
        value: PropValue::Array(items),
        ..
    }) = walked
        .entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case("Sequences"))
    else {
        return out;
    };
    for item in items.iter().take(crate::anim_seq::MAX_ANIM_SET_SEQUENCES) {
        let PropValue::Object(seq_ref) = *item else {
            continue;
        };
        if seq_ref <= 0 {
            continue;
        }
        let Ok(seq_props) = props::read_tagged(
            pkg,
            seq_ref,
            crate::anim_seq::ANIM_PROPERTY_OFFSET,
            &props::NoArrayTypes,
        ) else {
            continue;
        };
        let seq_name = seq_props.entries.iter().find_map(|e| {
            if e.index == 0
                && e.name.eq_ignore_ascii_case("SequenceName")
                && let PropValue::Name(ref n) = e.value
            {
                Some(n.clone())
            } else {
                None
            }
        });
        let Some(seq_name) = seq_name else {
            continue;
        };
        let notifies = extract_anim_sequence_ak_notifies(pkg, seq_ref as usize);
        if !notifies.is_empty() {
            out.insert(seq_name.to_ascii_lowercase(), notifies);
        }
    }
    out
}

fn load_clips_for_mesh(
    pkgs: &[&Package],
    mesh: &SkeletalMesh,
    anim_set_hints: &[&str],
    anim_cache: &mut DetMap<(usize, String), Option<AnimSet>>,
) -> DetMap<StoryAnimRole, LoadedStoryActorClip> {
    let candidates = discover_candidate_anim_sets(pkgs, anim_set_hints, mesh);
    if candidates.is_empty() {
        return DetMap::new();
    }

    // Decode each referenced AnimSet at most once across all actors in a map load.
    let mut keys: Vec<(usize, String)> = Vec::with_capacity(candidates.len());
    for (pkg_idx, set_path) in candidates {
        let key = (pkg_idx, set_path.to_ascii_lowercase());
        if !anim_cache.contains_key(&key) {
            let decoded = load_anim_set(pkgs[pkg_idx], &set_path).ok();
            anim_cache.insert(key.clone(), decoded);
        }
        if anim_cache.get(&key).is_some_and(Option::is_some) {
            keys.push(key);
        }
    }

    // Rank all candidate sequences per role so we only run `bind_sequence_by_bone_name` on the
    // winning sequence(s) for each role (deterministic tie-breaking by score desc, set order asc,
    // sequence index asc).
    let mut per_role: DetMap<StoryAnimRole, Vec<(u32, usize, usize)>> = DetMap::new();
    for (set_order, key) in keys.iter().enumerate() {
        let Some(Some(anim_set)) = anim_cache.get(key) else {
            continue;
        };
        for (seq_idx, seq) in anim_set.sequences.iter().enumerate() {
            if let Some(eye_role) = eye_rip_candidate(&key.1, &seq.name, anim_set_hints) {
                per_role.entry(eye_role).or_default().push((100, set_order, seq_idx));
            }
            if arena_boss_shot_candidate(&key.1, &seq.name, anim_set_hints) {
                // Prefer `Shot_1` (`InterpData_1` Arena Boss Card) over `Titlecard_Knuckledragger`
                // (`InterpData_11` Eye-Rip) for Knuckle Dragger's `TitleCard` role.
                per_role
                    .entry(StoryAnimRole::TitleCard)
                    .or_default()
                    .push((110, set_order, seq_idx));
            } else if title_card_candidate(&key.1, &seq.name, anim_set_hints) {
                per_role.entry(StoryAnimRole::TitleCard).or_default().push((100, set_order, seq_idx));
            } else if let Some(role) = classify_story_anim_role(&seq.name)
                && let Some(score) = score_story_anim_for_role(&seq.name, role)
            {
                per_role
                    .entry(role)
                    .or_default()
                    .push((score, set_order, seq_idx));
            }
        }
    }

    let mut clips: DetMap<StoryAnimRole, LoadedStoryActorClip> = DetMap::new();
    let mut notify_cache: DetMap<(usize, String), DetMap<String, Vec<StoryAnimNotifyAkEvent>>> =
        DetMap::new();
    for (role, mut ranked) in per_role {
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
        for (_, set_order, seq_idx) in ranked {
            let Some(Some(anim_set)) = anim_cache.get(&keys[set_order]) else {
                continue;
            };
            let Some(mut bound) = bind_sequence_by_bone_name(anim_set, seq_idx, mesh) else {
                continue;
            };
            let _ = align_root_track_to_bind_convention(mesh, &mut bound);
            // Pin horizontal XY root drift to `(0, 0)` on `IntroDig` (`Anim_Glacial_Claptrap.ClaptrapIntro`)
            // and all interactive clips at the actor's live world anchor (`WillowAIMoveNode_18`) while
            // keeping vertical bounce and digging/shovel motion (fixing Claptrap rolling `+198 uu` behind
            // the camera by `t = 4 s`; `UNVERIFIED` host stabilization). Preserve authored root yaw on
            // `IntroDig` and `IntroSpeech` (matching live `Borderlands2.exe` `WillowAIPawn_0` constant
            // pawn yaw across both acts so Claptrap digs sideways at the corpse and turns smoothly to
            // face the player with zero Act 1 -> Act 2 snap). Skip root-motion rebasing completely for
            // `EyeRip` (`Titlecard_Knuckledragger`) and `EyeRipVictim`
            // (`Titlecard_Knuckledragger_Claptrap`) so their paired `InterpData_11` Matinee XYZ/yaw motion
            // stays mutually synchronized relative to `SkeletalMeshActor_{1,3}`. `TitleCard` rebases
            // cleanly and aligns heading to the freeze-pose roar window.
            let is_title_card = role == StoryAnimRole::TitleCard;
            let is_eye_rip = matches!(role, StoryAnimRole::EyeRip | StoryAnimRole::EyeRipVictim);
            let preserve_authored_yaw = matches!(
                role,
                StoryAnimRole::TitleCard | StoryAnimRole::IntroDig | StoryAnimRole::IntroSpeech
            );
            if !is_eye_rip {
                let cinematic = false;
                rebase_root_motion_inner(mesh, &mut bound, cinematic, !preserve_authored_yaw);
                if is_title_card {
                    let _ = align_title_card_freeze_heading(
                        mesh,
                        &mut bound,
                        TITLE_CARD_FREEZE_POSE_REF_SEC,
                    );
                }
            }
            let sequence = anim_set.sequences[seq_idx].clone();
            let duration_sec = if sequence.frame_rate.is_finite() && sequence.frame_rate > 0.0 {
                let d = (sequence.frame_count as f64) / f64::from(sequence.frame_rate);
                let d32 = d as f32;
                if d32.is_finite() && d32 >= 0.0 { d32 } else { 0.0 }
            } else {
                0.0
            };
            let name = sequence.name.clone();
            let set_key = &keys[set_order];
            let ak_notifies = notify_cache
                .entry(set_key.clone())
                .or_insert_with(|| extract_anim_set_ak_notifies(pkgs[set_key.0], &set_key.1))
                .get(&name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            clips.insert(
                role,
                LoadedStoryActorClip {
                    role,
                    name,
                    sequence,
                    bound,
                    duration_sec,
                    ak_notifies,
                },
            );
            break;
        }
    }
    // The host's last-resort fallback takes any available clip. A title/cutscene-only set
    // must not turn into the actor's idle or attack when gameplay clips are absent.
    if !clips.is_empty()
        && clips
            .keys()
            .all(|r| matches!(r, StoryAnimRole::TitleCard | StoryAnimRole::EyeRip | StoryAnimRole::EyeRipVictim))
    {
        clips.clear();
    }
    clips
}

/// Extracts a finite 3-element float vector (`X`, `Y`, `Z`) from a tagged `Vector` struct property.
fn prop_struct_vec3(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let mut x = None;
    let mut y = None;
    let mut z = None;
    for f in fields {
        if let PropValue::Float(v) = f.value
            && v.is_finite()
        {
            if f.name.eq_ignore_ascii_case("X") {
                x = Some(v);
            } else if f.name.eq_ignore_ascii_case("Y") {
                y = Some(v);
            } else if f.name.eq_ignore_ascii_case("Z") {
                z = Some(v);
            }
        }
    }
    Some([x?, y?, z?])
}

/// Extracts `[pitch, yaw, roll]` in UE3 rotator units from a tagged `Rotator` struct property.
fn prop_struct_rotator(val: &PropValue) -> Option<[i32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let mut pitch = None;
    let mut yaw = None;
    let mut roll = None;
    for f in fields {
        if let PropValue::Int(v) = f.value {
            if f.name.eq_ignore_ascii_case("Pitch") {
                pitch = Some(v);
            } else if f.name.eq_ignore_ascii_case("Yaw") {
                yaw = Some(v);
            } else if f.name.eq_ignore_ascii_case("Roll") {
                roll = Some(v);
            }
        }
    }
    Some([pitch?, yaw?, roll?])
}

/// Converts LOD 0 of a decoded UE3 [`crate::mesh::MeshAsset`] into a single-bone rigid
/// [`SkeletalMesh`] (plus full material paths parallel to `mesh.materials`) with strict bounds
/// checks so [`StoryHeldPropAsset`] renders directly through `SkinnedSharedPipelines`.
pub fn static_mesh_lod0_to_rigid_skeletal_mesh(
    asset: &crate::mesh::MeshAsset,
) -> Option<(SkeletalMesh, Vec<String>)> {
    let lod = asset.lods.first()?;
    if lod.vertices.is_empty() || lod.indices.len() < 3 {
        return None;
    }
    let vert_count = lod.vertices.len();
    let mut vertices = Vec::with_capacity(vert_count);
    for (idx, v) in lod.vertices.iter().enumerate() {
        if !v.position.iter().all(|c| c.is_finite()) {
            return None;
        }
        let uv = v
            .uvs
            .first()
            .copied()
            .filter(|uv| uv[0].is_finite() && uv[1].is_finite())
            .unwrap_or([0.0, 0.0]);
        vertices.push(SkinVertex::new(
            v.position,
            uv,
            idx,
            vec![Influence::new(0, 1.0)],
        ));
    }

    let mut material_paths: Vec<String> = Vec::new();
    let mut material_leaves: Vec<String> = Vec::new();
    let mut mat_map: DetMap<String, usize> = DetMap::new();
    let mut sections: Vec<SkinSection> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for sec in &lod.sections {
        let face_count = usize::try_from(sec.face_count).ok()?;
        let first_idx = usize::try_from(sec.first_index).ok()?;
        let idx_count = face_count.checked_mul(3)?;
        let end_idx = first_idx.checked_add(idx_count)?;
        if face_count == 0 || end_idx > lod.indices.len() {
            continue;
        }
        let raw_mat = sec.material_path.trim();
        let mat_key = if raw_mat.is_empty() || raw_mat.eq_ignore_ascii_case("none") {
            "PropDefault".to_string()
        } else {
            raw_mat.to_string()
        };
        let lower_key = mat_key.to_ascii_lowercase();
        let mat_slot = if let Some(&slot) = mat_map.get(&lower_key) {
            slot
        } else {
            let slot = material_paths.len();
            material_paths.push(mat_key.clone());
            let leaf = mat_key.rsplit('.').next().unwrap_or(&mat_key).to_string();
            material_leaves.push(leaf);
            mat_map.insert(lower_key, slot);
            slot
        };
        let out_first = indices.len();
        let Some(face_slice) = lod.indices.get(first_idx..end_idx) else {
            continue;
        };
        for &vi in face_slice {
            if usize::try_from(vi).ok().is_none_or(|u| u >= vert_count) {
                return None;
            }
            indices.push(vi);
        }
        sections.push(SkinSection::new(mat_slot, out_first, face_count));
    }

    if sections.is_empty() {
        let tri_count = lod.indices.len() / 3;
        if tri_count == 0 {
            return None;
        }
        let usable = tri_count.checked_mul(3)?;
        let Some(usable_slice) = lod.indices.get(..usable) else {
            return None;
        };
        for &vi in usable_slice {
            if usize::try_from(vi).ok().is_none_or(|u| u >= vert_count) {
                return None;
            }
            indices.push(vi);
        }
        material_paths.push("PropDefault".to_string());
        material_leaves.push("PropDefault".to_string());
        sections.push(SkinSection::new(0, 0, tri_count));
    }

    let bones = vec![Bone::new("PropRoot", None, BoneTransform::IDENTITY)];
    let mesh = SkeletalMesh::new(bones, vertices, indices, sections, material_leaves);
    Some((mesh, material_paths))
}

/// Locates a cooked `SkeletalMeshSocket` export attached to `mesh_export` (matched by socket name
/// and skeletal-mesh outer path leaf, case-insensitive) and returns `(bone_name, rel_loc, rel_rot_ru)`.
fn find_skeletal_mesh_socket(
    pkgs: &[&Package],
    mesh_export: &str,
    socket_name: &str,
) -> Option<(String, [f32; 3], [i32; 3])> {
    let mesh_leaf = mesh_export
        .rsplit('.')
        .next()
        .unwrap_or(mesh_export)
        .to_ascii_lowercase();
    for &pkg in pkgs {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !cls.eq_ignore_ascii_case("SkeletalMeshSocket") {
                continue;
            }
            let Ok(path) = pkg.path_of(exp) else { continue };
            if !mesh_leaf.is_empty() && !path.to_ascii_lowercase().contains(&mesh_leaf) {
                continue;
            }
            let Ok(walked) = props::read_tagged(
                pkg,
                exp,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &props::NoArrayTypes,
            ) else {
                continue;
            };
            let mut found_socket: Option<String> = None;
            let mut found_bone: Option<String> = None;
            let mut loc = [0.0f32; 3];
            let mut rot = [0i32; 3];
            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("SocketName")
                    && let PropValue::Name(ref s) = entry.value
                {
                    found_socket = Some(s.clone());
                } else if entry.name.eq_ignore_ascii_case("BoneName")
                    && let PropValue::Name(ref b) = entry.value
                {
                    found_bone = Some(b.clone());
                } else if entry.name.eq_ignore_ascii_case("RelativeLocation")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                {
                    loc = v;
                } else if entry.name.eq_ignore_ascii_case("RelativeRotation")
                    && let Some(r) = prop_struct_rotator(&entry.value)
                {
                    rot = r;
                }
            }
            if found_socket
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(socket_name))
                && let Some(bone) = found_bone
                && !bone.is_empty()
                && !bone.eq_ignore_ascii_case("none")
            {
                return Some((bone, loc, rot));
            }
        }
    }
    None
}

/// Scans loaded packages for a cooked `StaticMeshComponent` referencing `mesh_leaf`, preferring
/// exports whose object path contains any substring in `preferred_outers`. Returns
/// `(static_mesh_path, translation, rotation_ru, combined_scale)`.
fn find_static_mesh_component_for_prop(
    pkgs: &[&Package],
    mesh_leaf: &str,
    preferred_outers: &[&str],
) -> Option<(String, [f32; 3], [i32; 3], [f32; 3])> {
    let mut best: Option<(u32, String, [f32; 3], [i32; 3], [f32; 3])> = None;
    for &pkg in pkgs {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !cls.eq_ignore_ascii_case("StaticMeshComponent") {
                continue;
            }
            let Ok(exp_path) = pkg.path_of(exp) else { continue };
            let exp_path_lower = exp_path.to_ascii_lowercase();
            let mut outer_rank = 0u32;
            for (i, pref) in preferred_outers.iter().enumerate() {
                if exp_path_lower.contains(&pref.to_ascii_lowercase()) {
                    outer_rank = (preferred_outers.len() - i) as u32 + 1;
                    break;
                }
            }
            let walked = props::read_tagged(pkg, exp, 8, &props::NoArrayTypes)
                .or_else(|_| props::read_tagged(pkg, exp, 4, &props::NoArrayTypes));
            let Ok(walked) = walked else { continue };

            let mut mesh_path: Option<String> = None;
            let mut translation = [0.0f32; 3];
            let mut rotation = [0i32; 3];
            let mut uniform_scale = 1.0f32;
            let mut scale3d = [1.0f32; 3];
            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("StaticMesh")
                    && let PropValue::Object(obj_ref) = entry.value
                    && obj_ref != 0
                    && let Ok(p) = pkg.path_of(obj_ref)
                {
                    mesh_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("Translation")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                {
                    translation = v;
                } else if entry.name.eq_ignore_ascii_case("Rotation")
                    && let Some(r) = prop_struct_rotator(&entry.value)
                {
                    rotation = r;
                } else if entry.name.eq_ignore_ascii_case("Scale")
                    && let PropValue::Float(s) = entry.value
                    && s.is_finite()
                    && s.abs() > 1e-4
                {
                    uniform_scale = s;
                } else if entry.name.eq_ignore_ascii_case("Scale3D")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                    && v.iter().all(|c| c.abs() > 1e-4)
                {
                    scale3d = v;
                }
            }
            let Some(ref mp) = mesh_path else { continue };
            let leaf = mp.rsplit('.').next().unwrap_or(mp);
            if !leaf.eq_ignore_ascii_case(mesh_leaf) {
                continue;
            }
            let combined_scale = [
                scale3d[0] * uniform_scale,
                scale3d[1] * uniform_scale,
                scale3d[2] * uniform_scale,
            ];
            let score = outer_rank * 10
                + u32::from(
                    translation.iter().any(|c| c.abs() > 1e-4)
                        || rotation.iter().any(|&c| c != 0)
                        || (uniform_scale - 1.0).abs() > 1e-4,
                );
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, mp.clone(), translation, rotation, combined_scale));
            }
        }
    }
    best.map(|(_, mp, t, r, s)| (mp, t, r, s))
}

/// Finds a `StaticMesh` export across loaded `pkgs` matching `preferred_path` or `leaf_name`.
fn find_static_mesh_export(
    pkgs: &[&Package],
    preferred_path: Option<&str>,
    leaf_name: &str,
) -> Option<(usize, i32, String)> {
    let mut leaf_fallback: Option<(usize, i32, String)> = None;
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !cls.eq_ignore_ascii_case("StaticMesh") {
                continue;
            }
            let Ok(path) = pkg.path_of(exp) else { continue };
            if preferred_path.is_some_and(|pref| path.eq_ignore_ascii_case(pref)) {
                return Some((pkg_idx, exp, path));
            }
            let leaf = path.rsplit('.').next().unwrap_or(&path);
            if leaf.eq_ignore_ascii_case(leaf_name) && leaf_fallback.is_none() {
                leaf_fallback = Some((pkg_idx, exp, path));
            }
        }
    }
    leaf_fallback
}

/// Dynamically finds an `InterpActor` export attached to a skeleton bone (`BaseBoneName`) whose
/// `StaticMeshComponent` references a `StaticMesh` matching `mesh_leaf` (e.g., `Glacial_Dynamic.upk`
/// `InterpActor_20`: `Char_ClapTrap.Meshes.ClapTrapEye` attached to Knuckle Dragger's `lFinger43`
/// with live-confirmed `RelativeLocation` / `RelativeRotation`, `ORACLE-LIVE-2` `eye_rip_truth.json`).
/// Returns `(mesh_path, base_bone_name, rel_loc, rel_rot_ru, actor_scale3d, comp_trans, comp_rot_ru, comp_scale3d)`.
#[allow(clippy::type_complexity)]
fn find_bone_attached_interp_actor_for_prop(
    pkgs: &[&Package],
    mesh_leaf: &str,
) -> Option<(String, String, [f32; 3], [i32; 3], [f32; 3], [f32; 3], [i32; 3], [f32; 3])> {
    for &pkg in pkgs {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !cls.eq_ignore_ascii_case("InterpActor") {
                continue;
            }
            let walked = props::read_tagged(pkg, exp, 26, &props::NoArrayTypes)
                .or_else(|_| props::read_tagged(pkg, exp, 4, &props::NoArrayTypes))
                .or_else(|_| props::read_tagged(pkg, exp, 8, &props::NoArrayTypes));
            let Ok(walked) = walked else { continue };

            let mut base_bone: Option<String> = None;
            let mut rel_loc = [0.0f32; 3];
            let mut rel_rot = [0i32; 3];
            let mut draw_scale = 1.0f32;
            let mut draw_scale3d = [1.0f32; 3];
            let mut smc_ref: i32 = 0;

            for entry in &walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("BaseBoneName") {
                    if let PropValue::Name(n) = &entry.value {
                        let s = n.trim();
                        if !s.is_empty() && !s.eq_ignore_ascii_case("None") {
                            base_bone = Some(s.to_string());
                        }
                    }
                } else if entry.name.eq_ignore_ascii_case("RelativeLocation")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                {
                    rel_loc = v;
                } else if entry.name.eq_ignore_ascii_case("RelativeRotation")
                    && let Some(r) = prop_struct_rotator(&entry.value)
                {
                    rel_rot = r;
                } else if entry.name.eq_ignore_ascii_case("DrawScale")
                    && let PropValue::Float(s) = entry.value
                    && s.is_finite()
                    && s.abs() > 1e-4
                {
                    draw_scale = s;
                } else if entry.name.eq_ignore_ascii_case("DrawScale3D")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                    && v.iter().all(|c| c.abs() > 1e-4)
                {
                    draw_scale3d = v;
                } else if entry.name.eq_ignore_ascii_case("StaticMeshComponent")
                    && let PropValue::Object(obj_ref) = entry.value
                    && obj_ref > 0
                {
                    smc_ref = obj_ref;
                }
            }

            let Some(bone_name) = base_bone else { continue };
            if smc_ref <= 0 {
                continue;
            }
            let smc_walked = props::read_tagged(pkg, smc_ref, 8, &props::NoArrayTypes)
                .or_else(|_| props::read_tagged(pkg, smc_ref, 4, &props::NoArrayTypes));
            let Ok(smc_walked) = smc_walked else { continue };

            let mut mesh_path: Option<String> = None;
            let mut comp_t = [0.0f32; 3];
            let mut comp_r = [0i32; 3];
            let mut comp_s = 1.0f32;
            let mut comp_s3 = [1.0f32; 3];
            for entry in &smc_walked.entries {
                if entry.index != 0 {
                    continue;
                }
                if entry.name.eq_ignore_ascii_case("StaticMesh")
                    && let PropValue::Object(obj_ref) = entry.value
                    && obj_ref != 0
                    && let Ok(p) = pkg.path_of(obj_ref)
                {
                    mesh_path = Some(p);
                } else if entry.name.eq_ignore_ascii_case("Translation")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                {
                    comp_t = v;
                } else if entry.name.eq_ignore_ascii_case("Rotation")
                    && let Some(r) = prop_struct_rotator(&entry.value)
                {
                    comp_r = r;
                } else if entry.name.eq_ignore_ascii_case("Scale")
                    && let PropValue::Float(s) = entry.value
                    && s.is_finite()
                    && s.abs() > 1e-4
                {
                    comp_s = s;
                } else if entry.name.eq_ignore_ascii_case("Scale3D")
                    && let Some(v) = prop_struct_vec3(&entry.value)
                    && v.iter().all(|c| c.abs() > 1e-4)
                {
                    comp_s3 = v;
                }
            }
            let Some(mp) = mesh_path else { continue };
            let leaf = mp.rsplit('.').next().unwrap_or(&mp);
            if !leaf.eq_ignore_ascii_case(mesh_leaf) {
                continue;
            }
            let actor_scale = [
                draw_scale3d[0] * draw_scale,
                draw_scale3d[1] * draw_scale,
                draw_scale3d[2] * draw_scale,
            ];
            let comp_scale = [comp_s3[0] * comp_s, comp_s3[1] * comp_s, comp_s3[2] * comp_s];
            return Some((mp, bone_name, rel_loc, rel_rot, actor_scale, comp_t, comp_r, comp_scale));
        }
    }
    None
}

/// Dynamically extracts all cooked 3D held props (`Shovel` + `EchoDevice` for Claptrap,
/// `ClaptrapEye` for Knuckle Dragger) from `pkgs` using `InterpActor.BaseBoneName`,
/// `StaticMeshComponent`, `SkeletalMeshSocket`, `StaticMesh`, and material texture chains
/// (zero hardcoded export indices or world coordinates; confirmed live in `ORACLE-LIVE-2`).
fn extract_held_props_for_actor_cached(
    pkgs: &[&Package],
    archetype: StoryActorArchetype,
    mesh_export: &str,
    mesh: &SkeletalMesh,
    tfc_dir: Option<&Path>,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
) -> Vec<StoryHeldPropAsset> {
    struct PropSpec {
        kind: StoryHeldPropKind,
        mesh_leaf: &'static str,
        preferred_outers: &'static [&'static str],
        socket_name: Option<&'static str>,
        fallback_bone: &'static str,
        /// When `true`, prefer a bone-attached `InterpActor` (`BaseBoneName` + `RelativeLocation`
        /// + `RelativeRotation`, e.g. `Glacial_Dynamic.upk` `InterpActor_20` on `lFinger43`),
        /// falling back to the hand socket origin if absent.
        prefer_bone_attached_interp_actor: bool,
    }

    let specs: &[PropSpec] = match archetype {
        StoryActorArchetype::Claptrap => &[
            PropSpec {
                kind: StoryHeldPropKind::Shovel,
                mesh_leaf: "Shovel",
                preferred_outers: &["pawn_claptrap", "bodyclass_npcclaptrap"],
                socket_name: None,
                fallback_bone: "Bone_FingerR_A",
                prefer_bone_attached_interp_actor: false,
            },
            PropSpec {
                kind: StoryHeldPropKind::EchoDevice,
                mesh_leaf: "Echo_Communicator",
                preferred_outers: &["pawn_claptrap", "bodyclass_npcclaptrap"],
                socket_name: Some("RightHand"),
                fallback_bone: "Bone_FingerR_A",
                prefer_bone_attached_interp_actor: false,
            },
        ],
        StoryActorArchetype::BossKnuckleDragger => &[PropSpec {
            kind: StoryHeldPropKind::ClaptrapEye,
            mesh_leaf: "ClapTrapEye",
            preferred_outers: &["interpactor_20", "bodyclass_primalbeast_knuckledragger"],
            socket_name: Some("R_Hand_Front"),
            fallback_bone: "lFinger43",
            prefer_bone_attached_interp_actor: true,
        }],
        _ => return Vec::new(),
    };

    let mut out = Vec::new();
    for spec in specs {
        let interp_attach = if spec.prefer_bone_attached_interp_actor {
            find_bone_attached_interp_actor_for_prop(pkgs, spec.mesh_leaf)
        } else {
            None
        };
        let comp = if interp_attach.is_none() {
            find_static_mesh_component_for_prop(pkgs, spec.mesh_leaf, spec.preferred_outers)
        } else {
            None
        };
        let preferred_mesh_path = interp_attach
            .as_ref()
            .map(|a| a.0.as_str())
            .or_else(|| comp.as_ref().map(|c| c.0.as_str()));
        let Some((sm_pkg_idx, sm_exp, sm_path)) =
            find_static_mesh_export(pkgs, preferred_mesh_path, spec.mesh_leaf)
        else {
            continue;
        };
        let Ok(static_mesh) = read_mesh(
            pkgs[sm_pkg_idx],
            sm_exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &props::NoArrayTypes,
        ) else {
            continue;
        };
        let Some((prop_mesh, mat_paths)) = static_mesh_lod0_to_rigid_skeletal_mesh(&static_mesh)
        else {
            continue;
        };

        let (
            resolved_bone_name,
            resolved_socket_name,
            socket_location,
            socket_rotation_ru,
            socket_scale,
            component_translation,
            component_rotation_ru,
            component_scale,
        ) = if let Some((_, bone_name, rel_loc, rel_rot, actor_scale, comp_t, comp_r, comp_s)) =
            interp_attach
        {
            (
                bone_name,
                None,
                rel_loc,
                rel_rot,
                actor_scale,
                comp_t,
                comp_r,
                comp_s,
            )
        } else {
            let (bone_name, sock_loc, sock_rot) = if let Some(sock_name) = spec.socket_name {
                find_skeletal_mesh_socket(pkgs, mesh_export, sock_name)
                    .unwrap_or_else(|| (spec.fallback_bone.to_string(), [0.0; 3], [0; 3]))
            } else {
                (spec.fallback_bone.to_string(), [0.0; 3], [0; 3])
            };
            let (ct, cr, cs) = if let Some((_, t, r, s)) = comp {
                if spec.prefer_bone_attached_interp_actor {
                    ([0.0, 0.0, 0.0], [0, 0, 0], s)
                } else {
                    (t, r, s)
                }
            } else {
                ([0.0, 0.0, 0.0], [0, 0, 0], [1.0, 1.0, 1.0])
            };
            (
                bone_name,
                spec.socket_name.map(str::to_string),
                sock_loc,
                sock_rot,
                [1.0, 1.0, 1.0],
                ct,
                cr,
                cs,
            )
        };

        let Some(bone_index) = mesh
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(&resolved_bone_name))
            .or_else(|| {
                mesh.bones
                    .iter()
                    .position(|b| b.name.eq_ignore_ascii_case(spec.fallback_bone))
            })
        else {
            continue;
        };

        let mut material_diffuses = Vec::with_capacity(mat_paths.len());
        let mut material_normals = Vec::with_capacity(mat_paths.len());
        for mp in &mat_paths {
            material_diffuses.push(decode_material_diffuse_rgba_with_cache(
                pkgs, mp, tfc_dir, tex_cache,
            ));
            let nrm = resolve_normal_texture_path_from_material(pkgs, mp)
                .and_then(|tp| decode_diffuse_rgba_with_cache(pkgs, &tp, tfc_dir, tex_cache));
            material_normals.push(nrm);
        }

        out.push(StoryHeldPropAsset {
            kind: spec.kind,
            mesh_export: sm_path,
            socket_name: resolved_socket_name,
            bone_name: mesh.bones[bone_index].name.clone(),
            bone_index,
            socket_location,
            socket_rotation_ru,
            socket_scale,
            component_translation,
            component_rotation_ru,
            component_scale,
            mesh: prop_mesh,
            material_diffuses,
            material_normals,
        });
    }
    out
}

fn load_story_actor_from_packages_cached(
    pkgs: &[&Package],
    tfc_dir: Option<&Path>,
    archetype: StoryActorArchetype,
    tex_cache: &mut DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>>,
    anim_cache: &mut DetMap<(usize, String), Option<AnimSet>>,
) -> Option<LoadedStoryActorAsset> {
    let hints = archetype.mesh_search_hints();
    let mut found_mesh: Option<(usize, i32, String)> = None;
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        if let Some((exp, path)) = find_skeletal_mesh_export(pkg, hints.mesh_exports) {
            found_mesh = Some((pkg_idx, exp, path));
            break;
        }
    }
    let (mesh_pkg_idx, mesh_exp, mesh_export) = found_mesh?;
    let mesh_pkg = pkgs[mesh_pkg_idx];
    let mesh = lod0_to_skeletal_mesh(mesh_pkg, mesh_exp).ok()?;
    let (ground_offset_z_uu, bounds_height_uu) = compute_mesh_vertical_bounds(
        &mesh.mesh,
        mesh.bounds_origin[2],
        mesh.bounds_extent[2],
    );
    let material_diffuses = extract_material_diffuses_for_skeletal_mesh_cached(
        pkgs,
        &mesh,
        hints.material_overrides,
        tfc_dir,
        tex_cache,
    );
    let material_normals = extract_material_textures_for_skeletal_mesh_cached(
        pkgs,
        &mesh,
        hints.material_overrides,
        tfc_dir,
        tex_cache,
        resolve_normal_texture_path_from_material,
    );
    let material_masks = extract_material_textures_for_skeletal_mesh_cached(
        pkgs,
        &mesh,
        hints.material_overrides,
        tfc_dir,
        tex_cache,
        resolve_masks_texture_path_from_material,
    );
    let mut material_creature_colors = extract_material_creature_colors_for_skeletal_mesh(
        pkgs,
        &mesh,
        hints.material_overrides,
    );
    if archetype == StoryActorArchetype::ResistanceFighter {
        apply_resistance_fighter_body_palette(&mesh, &mut material_creature_colors);
    }
    let diffuse_rgba = extract_diffuse_for_skeletal_mesh_cached(
        pkgs,
        &mesh,
        hints.material_overrides,
        tfc_dir,
        tex_cache,
    )
    .or_else(|| material_diffuses.iter().find_map(Clone::clone));
    let clips = load_clips_for_mesh(pkgs, &mesh.mesh, hints.anim_sets, anim_cache);
    let held_props = extract_held_props_for_actor_cached(
        pkgs,
        archetype,
        &mesh_export,
        &mesh.mesh,
        tfc_dir,
        tex_cache,
    );
    let ground_offset_z_uu = refine_ground_offset_from_idle_clip(
        &mesh.mesh,
        &clips,
        ground_offset_z_uu,
        bounds_height_uu,
    );

    Some(LoadedStoryActorAsset {
        archetype,
        package_name: mesh_pkg.name.clone(),
        mesh_export,
        mesh,
        diffuse_rgba,
        material_diffuses,
        material_normals,
        material_masks,
        material_creature_colors,
        clips,
        held_props,
        bounds_height_uu,
        ground_offset_z_uu,
    })
}

/// Loads `archetype`'s LOD 0 [`NativeSkeletalMesh`], optional RGBA8 diffuse texture, bound
/// [`StoryAnimRole`] clips, and vertical ground bounds from a single already-loaded [`Package`].
///
/// Returns `None` cleanly if `pkg` does not contain a matching `SkeletalMesh` export or if LOD 0
/// decoding fails. Missing diffuse textures (including absent `.tfc` files when `tfc_dir` is
/// `None`) and missing `AnimSet`s degrade gracefully to `None` / empty `clips`.
pub fn load_story_actor_from_package(
    pkg: &Package,
    tfc_dir: Option<&Path>,
    archetype: StoryActorArchetype,
) -> Option<LoadedStoryActorAsset> {
    let mut tex_cache = DetMap::new();
    let mut anim_cache = DetMap::new();
    load_story_actor_from_packages_cached(&[pkg], tfc_dir, archetype, &mut tex_cache, &mut anim_cache)
}

fn resolve_effective_cooked_dir(dir: &Path) -> PathBuf {
    if let Ok(Some(cooked)) = install::cooked_folder(dir) {
        return cooked;
    }
    dir.to_path_buf()
}

fn ends_with_ascii_ignore_case(s: &str, ascii_suffix: &str) -> bool {
    let sb = s.as_bytes();
    let suf = ascii_suffix.as_bytes();
    sb.len() >= suf.len() && sb[sb.len() - suf.len()..].eq_ignore_ascii_case(suf)
}

fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, ascii_suffix: &str) -> Option<&'a str> {
    if ends_with_ascii_ignore_case(s, ascii_suffix) {
        // Safe UTF-8 boundary: `ascii_suffix` is pure ASCII, so `s.len() - ascii_suffix.len()`
        // always falls on a valid char boundary.
        Some(&s[..s.len() - ascii_suffix.len()])
    } else {
        None
    }
}

fn normalize_map_base_stem(map_stem: &str) -> String {
    let trimmed = map_stem.trim();
    let without_ext = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    strip_ascii_suffix_ignore_case(without_ext, "_p")
        .unwrap_or(without_ext)
        .to_string()
}

fn is_skipped_sublevel(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    SKIPPED_SUBLEVEL_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

/// Reads `LevelStreaming*` `PackageName` properties from a persistent map package so streaming
/// sublevels (such as `SouthernShelf_Dynamic`, `SouthernShelf_Freighter`, `Sanctuary_Combat`) are
/// discovered automatically without hardcoding every sublevel suffix.
fn discover_streaming_sublevel_filenames(persistent_pkg: &Package) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen: DetSet<String> = DetSet::new();
    for idx in 1..=persistent_pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Some(cls) = export_class_leaf(persistent_pkg, exp) else {
            continue;
        };
        if !cls.to_ascii_lowercase().starts_with("levelstreaming") {
            continue;
        }
        let Ok(walked) = props::read_tagged(
            persistent_pkg,
            exp,
            SKELETAL_MESH_PROPERTY_OFFSET,
            &props::NoArrayTypes,
        ) else {
            continue;
        };
        for entry in &walked.entries {
            if entry.index == 0
                && entry.name.eq_ignore_ascii_case("PackageName")
                && let PropValue::Name(ref sub) = entry.value
            {
                let sub_trim = sub.trim();
                if sub_trim.is_empty()
                    || sub_trim.eq_ignore_ascii_case("none")
                    || is_skipped_sublevel(sub_trim)
                {
                    continue;
                }
                let filename = if ends_with_ascii_ignore_case(sub_trim, ".upk") {
                    sub_trim.to_string()
                } else {
                    format!("{sub_trim}.upk")
                };
                if seen.insert(filename.to_ascii_lowercase()) {
                    names.push(filename);
                }
            }
        }
    }
    names
}

/// Loads `paths` concurrently using bounded `std::thread::scope` workers (`1..=MAX_CAST_LOAD_WORKERS`)
/// while returning loaded packages in the exact deterministic input order of `paths`.
fn load_packages_parallel(paths: &[PathBuf]) -> Vec<Option<Arc<Package>>> {
    if paths.is_empty() {
        return Vec::new();
    }
    let cpus = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let workers = cpus.clamp(1, MAX_CAST_LOAD_WORKERS).min(paths.len());
    if workers <= 1 {
        return paths.iter().map(|p| Package::load(p).ok()).collect();
    }

    let next = AtomicUsize::new(0);
    let next_ref = &next;
    let per_worker: Vec<Vec<(usize, Option<Arc<Package>>)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= paths.len() {
                            break;
                        }
                        local.push((idx, Package::load(&paths[idx]).ok()));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });

    let mut slots: Vec<Option<Option<Arc<Package>>>> = (0..paths.len()).map(|_| None).collect();
    for batch in per_worker {
        for (idx, pkg) in batch {
            slots[idx] = Some(pkg);
        }
    }
    slots.into_iter().flatten().collect()
}

fn queue_unique_upk(
    cooked: &Path,
    filename: &str,
    seen_files: &mut DetSet<String>,
    pending: &mut Vec<PathBuf>,
) {
    let key = filename.trim().to_ascii_lowercase();
    if key.is_empty() || seen_files.contains(&key) {
        return;
    }
    if let Ok(Some(path)) = install::resolve_child(cooked, filename.trim())
        && path.is_file()
        && seen_files.insert(key)
    {
        pending.push(path);
    }
}

/// Loads all requested opening-campaign `archetypes` for `map_stem` (e.g. `"Glacial_P"`,
/// `"SouthernShelf_P"`, `"Ice_P"`, `"Sanctuary_P"`) from `cooked_dir` (accepting either
/// `WillowGame/CookedPCConsole` or a Borderlands 2 install root).
///
/// Each `.upk` package is loaded **at most once** (deduplicated case-insensitively for Windows and
/// Aspyr Linux, with bounded `std::thread::scope` parallel package loading). Packages belonging to
/// `map_stem` (its `_Dynamic`, `_P`, and discovered streaming sublevels) are searched first; any
/// remaining requested archetypes fall back to their own [`StoryActorArchetype::mesh_search_hints`]
/// packages, still loading every unique `.upk` file at most once.
pub fn load_story_cast_for_map(
    cooked_dir: &Path,
    map_stem: &str,
    archetypes: &[StoryActorArchetype],
) -> DetMap<StoryActorArchetype, LoadedStoryActorAsset> {
    if archetypes.is_empty() {
        return DetMap::new();
    }
    let cooked = resolve_effective_cooked_dir(cooked_dir);
    if !cooked.is_dir() {
        return DetMap::new();
    }

    // Deduplicate requested archetypes while preserving deterministic order.
    let mut unique_archetypes: Vec<StoryActorArchetype> = Vec::new();
    let mut seen_arch: DetSet<StoryActorArchetype> = DetSet::new();
    for &arch in archetypes {
        if seen_arch.insert(arch) {
            unique_archetypes.push(arch);
        }
    }

    let mut seen_files: DetSet<String> = DetSet::new();
    let mut loaded_pkgs: Vec<Arc<Package>> = Vec::new();

    // Stage 1: Load the map's own _Dynamic and _P packages first (each at most once), plus any
    // non-audio/light/fx/px streaming sublevels declared by the persistent map.
    let base_stem = normalize_map_base_stem(map_stem);
    if !base_stem.is_empty() {
        let mut stage1_paths = Vec::new();
        let dynamic_name = format!("{base_stem}_Dynamic.upk");
        let persistent_name = format!("{base_stem}_P.upk");
        queue_unique_upk(&cooked, &dynamic_name, &mut seen_files, &mut stage1_paths);
        queue_unique_upk(&cooked, &persistent_name, &mut seen_files, &mut stage1_paths);
        if !map_stem.trim().is_empty() {
            let trimmed = map_stem.trim();
            let exact = if ends_with_ascii_ignore_case(trimmed, ".upk") {
                trimmed.to_string()
            } else {
                format!("{trimmed}.upk")
            };
            queue_unique_upk(&cooked, &exact, &mut seen_files, &mut stage1_paths);
        }

        let stage1_loaded = load_packages_parallel(&stage1_paths);
        let mut extra_sublevel_names = Vec::new();
        for pkg in stage1_loaded.into_iter().flatten() {
            if pkg.name.to_ascii_lowercase().ends_with("_p") {
                extra_sublevel_names.extend(discover_streaming_sublevel_filenames(&pkg));
            }
            loaded_pkgs.push(pkg);
        }

        let mut sublevel_paths = Vec::new();
        for sub_name in extra_sublevel_names {
            queue_unique_upk(&cooked, &sub_name, &mut seen_files, &mut sublevel_paths);
        }
        for pkg in load_packages_parallel(&sublevel_paths).into_iter().flatten() {
            loaded_pkgs.push(pkg);
        }
    }

    let mut result: DetMap<StoryActorArchetype, LoadedStoryActorAsset> = DetMap::new();
    let mut tex_cache: DetMap<(usize, i32), Option<(u32, u32, Vec<u8>)>> = DetMap::new();
    let mut anim_cache: DetMap<(usize, String), Option<AnimSet>> = DetMap::new();

    if !loaded_pkgs.is_empty() {
        let pkg_refs: Vec<&Package> = loaded_pkgs.iter().map(Arc::as_ref).collect();
        for &arch in &unique_archetypes {
            if let Some(asset) = load_story_actor_from_packages_cached(
                &pkg_refs,
                Some(&cooked),
                arch,
                &mut tex_cache,
                &mut anim_cache,
            ) {
                result.insert(arch, asset);
            }
        }
    }

    // Stage 2: For any requested archetypes not yet resolved (or missing diffuse/clips because
    // they live in another campaign map), load each remaining unique hinted UPK at most once.
    let needs_fallback: Vec<StoryActorArchetype> = unique_archetypes
        .iter()
        .copied()
        .filter(|a| match result.get(a) {
            None => true,
            Some(loaded) => loaded.diffuse_rgba.is_none() || loaded.clips.is_empty(),
        })
        .collect();

    if !needs_fallback.is_empty() {
        let mut fallback_paths = Vec::new();
        for &arch in &needs_fallback {
            for &pkg_hint in arch.mesh_search_hints().packages {
                queue_unique_upk(&cooked, pkg_hint, &mut seen_files, &mut fallback_paths);
            }
        }
        if !fallback_paths.is_empty() {
            let newly_loaded = load_packages_parallel(&fallback_paths);
            for pkg in newly_loaded.into_iter().flatten() {
                loaded_pkgs.push(pkg);
            }
            let pkg_refs: Vec<&Package> = loaded_pkgs.iter().map(Arc::as_ref).collect();
            for &arch in &needs_fallback {
                if let Some(asset) = load_story_actor_from_packages_cached(
                    &pkg_refs,
                    Some(&cooked),
                    arch,
                    &mut tex_cache,
                    &mut anim_cache,
                ) {
                    let replace = match result.get(&arch) {
                        None => true,
                        Some(prev) => {
                            let prev_slots =
                                prev.material_diffuses.iter().filter(|d| d.is_some()).count();
                            let next_slots =
                                asset.material_diffuses.iter().filter(|d| d.is_some()).count();
                            (asset.diffuse_rgba.is_some() && prev.diffuse_rgba.is_none())
                                || next_slots > prev_slots
                                || asset.clips.len() > prev.clips.len()
                        }
                    };
                    if replace {
                        result.insert(arch, asset);
                    }
                }
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
    use ow_package::testkit::PackageBuilder;

    #[test]
    fn story_actor_archetype_metadata_covers_all_23_campaign_and_sanctuary_characters() {
        assert_eq!(StoryActorArchetype::ALL.len(), 27);

        let mut names = DetSet::new();
        let mut named_friendly_count = 0usize;
        let mut ambient_friendly_count = 0usize;
        let mut boss_count = 0usize;
        let mut hostile_or_target_count = 0usize;

        for &arch in StoryActorArchetype::ALL {
            assert!(!arch.display_name().is_empty(), "{arch:?} display_name");
            assert!(
                names.insert(arch.display_name()),
                "duplicate display_name {}",
                arch.display_name()
            );
            assert!(
                arch.default_scale() > 0.0 && arch.default_scale().is_finite(),
                "{arch:?} scale"
            );
            assert!(
                arch.capsule_height_uu() > 0.0 && arch.capsule_height_uu().is_finite(),
                "{arch:?} capsule height"
            );
            assert!(
                !(arch.is_boss() && arch.is_friendly_npc()),
                "{arch:?} cannot be both boss and friendly NPC"
            );
            assert!(
                !(arch.is_ambient_npc() && arch.is_named_story_npc()),
                "{arch:?} cannot be both ambient and named story NPC"
            );

            if arch.is_named_story_npc() {
                named_friendly_count += 1;
            } else if arch.is_ambient_npc() {
                assert!(arch.is_friendly_npc(), "{arch:?} ambient NPC must be friendly");
                ambient_friendly_count += 1;
            } else if arch.is_boss() {
                boss_count += 1;
            } else {
                hostile_or_target_count += 1;
            }

            let hints = arch.mesh_search_hints();
            assert!(!hints.packages.is_empty(), "{arch:?} packages");
            assert!(!hints.mesh_exports.is_empty(), "{arch:?} mesh_exports");
            assert!(!hints.material_overrides.is_empty(), "{arch:?} material_overrides");
            assert!(!hints.anim_sets.is_empty(), "{arch:?} anim_sets");
        }

        assert_eq!(
            named_friendly_count, 11,
            "Claptrap, Hammerlock, Marcus, Scooter, Moxxi, Roland, Lilith, DrZed, Tannis, CrazyEarl, CorporalReiss"
        );
        assert_eq!(
            ambient_friendly_count, 3,
            "CitizenMale, CitizenFemale, ResistanceFighter"
        );
        assert_eq!(
            hostile_or_target_count, 9,
            "Monglet, Bullymong, Psycho, Marauder, SkagPup, TargetDummy, BanditBruiser, BanditMidget, BigBertha"
        );
        assert_eq!(boss_count, 4, "KnuckleDragger, Boom, Bewm, CaptainFlynt");
        assert!(!StoryActorArchetype::TargetDummy.is_friendly_npc());
        assert!(!StoryActorArchetype::TargetDummy.is_boss());
        assert!(!StoryActorArchetype::TargetDummy.is_ambient_npc());

        // Relative scale relationships observed from cooked archetypes.
        assert!(
            StoryActorArchetype::BullymongMonglet.default_scale()
                < StoryActorArchetype::BullymongAdult.default_scale()
        );
        assert!(
            StoryActorArchetype::BossBoom.default_scale()
                < StoryActorArchetype::BossBewm.default_scale()
        );
        assert!(StoryActorArchetype::BossCaptainFlynt.default_scale() > 1.0);
    }

    #[test]
    fn story_anim_role_classification_is_deterministic_and_accurate() {
        // Primary roles across NPC, Bullymong, Bandit, Nomad, Skag, and generic clip names.
        for clip in ["Idle", "Idle_var1", "Idle_Attention_var1", "Idle_Patrol", "idle"] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Idle),
                "expected Idle for {clip}"
            );
        }
        for clip in [
            "Run_F",
            "Run_F_var1",
            "move_F_var1",
            "Walk_F",
            "Jog_F",
            "Sprint",
            "Patrol_Walk_F",
            "walk",
            "run",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Move),
                "expected Move for {clip}"
            );
        }
        for clip in [
            "Attack_Melee_var1",
            "Attack_Punch_var1",
            "Attack_Bite_01",
            "Boss_Charge_Strike",
            "Melee_Weapon_var1",
            "Melee",
            "ADD_Firing",
            "shoot",
            "attack",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Attack),
                "expected Attack for {clip}"
            );
        }
        for clip in [
            "Death_Var1",
            "Death_Critical",
            "Death_Fire_var1",
            "Death_Head",
            "Death_Shield",
            "death",
            "Explode",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Death),
                "expected Death for {clip}"
            );
        }
        for clip in [
            "Talk_Loop",
            "Talking_Var1",
            "Casual_Var1",
            "Emphatic_var1",
            "Perch_Talk1_Loop",
            "talk",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Talk),
                "expected Talk for {clip}"
            );
        }
        for clip in [
            "perch_rummagebody_loop",
            "stuck_in_snow_loop",
            "pokefire_loop",
            "idle_typing_loop",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Work),
                "expected Work for {clip}"
            );
        }
        for clip in ["Wave_var1", "Wave_var2", "Claptrap_Clap"] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::Wave),
                "expected Wave for {clip}"
            );
        }
        assert_eq!(classify_story_anim_role("ClaptrapIntro"), Some(StoryAnimRole::IntroDig));
        assert_eq!(
            classify_story_anim_role("Claptrap_Introduction"),
            Some(StoryAnimRole::IntroSpeech)
        );
        assert_eq!(
            classify_story_anim_role("Claptrap_Stage_Sorry"),
            Some(StoryAnimRole::IntroSpeech)
        );

        // Hit-stagger / flinch reaction clips classify into HitReact (never Attack or Idle).
        for clip in [
            "HardFlinch_Crit_Head",
            "HitReact_F",
            "Hit_React",
            "Flinch_Front",
            "Stagger_Back",
            "Knockback_F",
            "Pain_Chest",
            "Hurt_F",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                Some(StoryAnimRole::HitReact),
                "expected HitReact for {clip}"
            );
        }

        // Unrelated or excluded clips must not falsely match.
        for ignored in [
            "",
            "Titlecard_Knuckledragger",
            "PhaseLock_Loop",
            "Aimoffset_Cc",
            "ADD_Flinch_Head",
            "Flinch_Loop",
            "Idle_Hurt",
            "Walk_Pain",
            "Idle_Turn_90_L",
            "perch_rummagebody_start",
        ] {
            assert_eq!(
                classify_story_anim_role(ignored),
                None,
                "expected None for {ignored}"
            );
        }

        // Work & Wave priority ordering.
        assert!(
            score_story_anim_for_role("perch_rummagebody_loop", StoryAnimRole::Work).unwrap()
                > score_story_anim_for_role("pokefire_loop", StoryAnimRole::Work).unwrap()
        );
        assert!(
            score_story_anim_for_role("Wave_var1", StoryAnimRole::Wave).unwrap()
                > score_story_anim_for_role("Claptrap_Clap", StoryAnimRole::Wave).unwrap()
        );

        // Priority ordering: primary forward/loop clips outscore fallback variants.
        assert!(
            score_story_anim_for_role("Idle", StoryAnimRole::Idle).unwrap()
                > score_story_anim_for_role("Idle_Patrol", StoryAnimRole::Idle).unwrap()
        );
        assert!(
            score_story_anim_for_role("Run_F", StoryAnimRole::Move).unwrap()
                > score_story_anim_for_role("Patrol_F", StoryAnimRole::Move).unwrap()
        );
        assert!(
            score_story_anim_for_role("Attack_Melee_var1", StoryAnimRole::Attack).unwrap()
                > score_story_anim_for_role("ADD_Firing", StoryAnimRole::Attack).unwrap()
        );
        assert!(
            score_story_anim_for_role("Death_Critical", StoryAnimRole::Death).unwrap()
                > score_story_anim_for_role("Death_Shield", StoryAnimRole::Death).unwrap()
        );
        assert!(
            score_story_anim_for_role("Talk_Loop", StoryAnimRole::Talk).unwrap()
                > score_story_anim_for_role("Wave_var1", StoryAnimRole::Talk).unwrap()
        );
    }

    #[test]
    fn mesh_vertical_bounds_and_ground_offset_handle_negative_feet_and_empty_meshes() {
        let bone = Bone::new("Root", None, BoneTransform::IDENTITY);
        let inf = vec![Influence::new(0, 1.0)];
        let mesh = SkeletalMesh::new(
            vec![bone],
            vec![
                SkinVertex::new([0.0, 0.0, -34.0], [0.0, 0.0], 0, inf.clone()),
                SkinVertex::new([10.0, 0.0, 112.5], [0.5, 0.5], 1, inf.clone()),
                SkinVertex::new([-5.0, 4.0, 240.0], [1.0, 1.0], 2, inf),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Synth.Mat".to_string()],
        );
        let (ground_z, height) = compute_mesh_vertical_bounds(&mesh, 100.0, 100.0);
        assert!((ground_z - (-34.0)).abs() < 1e-5, "min_z={ground_z}");
        assert!((height - 274.0).abs() < 1e-5, "height={height}");

        // Empty mesh falls back cleanly to prefix bounds (origin +/- extent).
        let empty = SkeletalMesh::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (fb_ground, fb_height) = compute_mesh_vertical_bounds(&empty, 90.0, 80.0);
        assert!((fb_ground - 10.0).abs() < 1e-5);
        assert!((fb_height - 160.0).abs() < 1e-5);

        // Non-finite fallback stays safe and finite.
        let (nan_ground, nan_height) = compute_mesh_vertical_bounds(&empty, f32::NAN, f32::INFINITY);
        assert_eq!((nan_ground, nan_height), (0.0, 0.0));
    }

    #[test]
    fn missing_packages_and_missing_meshes_return_cleanly_without_panicking() {
        // 1. Non-existent directory and empty directory return empty DetMap.
        let missing_dir = std::env::temp_dir().join(format!(
            "ow-story-a3-missing-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing_dir);
        let empty_result = load_story_cast_for_map(
            &missing_dir,
            "Glacial_P",
            &[StoryActorArchetype::Claptrap, StoryActorArchetype::BossKnuckleDragger],
        );
        assert!(empty_result.is_empty());

        std::fs::create_dir_all(&missing_dir).unwrap();
        let empty_dir_result = load_story_cast_for_map(
            &missing_dir,
            "SouthernShelf_P",
            StoryActorArchetype::ALL,
        );
        assert!(empty_dir_result.is_empty());
        let _ = std::fs::remove_dir_all(&missing_dir);

        // 2. Valid synthetic package with no matching SkeletalMesh returns None cleanly.
        let mut pb = PackageBuilder::new_empty();
        let obj_cls = pb.add_import("Core", "Class", 0, "Object");
        pb.add_export(obj_cls, "NotACharacter", vec![0, 0, 0, 0]);
        let raw = pb.build();
        let pkg = Package::from_bytes(
            PathBuf::from("SynthEmpty.upk"),
            "SynthEmpty".to_string(),
            &raw,
        )
        .expect("valid synthetic pkg");
        for &arch in StoryActorArchetype::ALL {
            assert!(
                load_story_actor_from_package(&pkg, None, arch).is_none(),
                "{arch:?} should return None on package without SkeletalMesh"
            );
        }

        // 3. Synthetic NativeSkeletalMesh with unresolved material returns None for diffuse.
        let empty_native = NativeSkeletalMesh::new(
            SkeletalMesh::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
            Vec::new(),
            vec!["Synth.MissingMat".to_string()],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );
        assert!(extract_diffuse_for_skeletal_mesh(&pkg, &empty_native, None).is_none());
    }

    #[test]
    fn extract_diffuse_walks_material_parent_chain_and_handles_cycles_safely() {
        // Synthetic 2x2 inline PF_A8R8G8B8 texture (BGRA byte order on disk -> RGBA decoded).
        let mut pb = PackageBuilder::new_empty();
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mic_cls = pb.add_import("Engine", "Class", 0, "MaterialInstanceConstant");

        // Build inline Texture2D payload: 4-byte prefix + Format tag + None + 16-byte header + 1 mip.
        let mut tex_payload = vec![0u8; 4];
        tex_payload.extend(pb.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
        tex_payload.extend(pb.none());
        tex_payload.extend([0u8; 16]); // native prefix before mip count
        tex_payload.extend(1i32.to_le_bytes()); // 1 mip
        // Inline mip record: flags=0, decoded=16, stored=16, offset=0, 16 BGRA bytes, width=2, height=2
        tex_payload.extend(0u32.to_le_bytes());
        tex_payload.extend(16u32.to_le_bytes());
        tex_payload.extend(16u32.to_le_bytes());
        tex_payload.extend(0u32.to_le_bytes());
        // 4 pixels of bright yellow (B=20, G=210, R=245, A=255)
        for _ in 0..4 {
            tex_payload.extend([20u8, 210, 245, 255]);
        }
        tex_payload.extend(2u32.to_le_bytes());
        tex_payload.extend(2u32.to_le_bytes());
        let tex_exp = pb.add_export(tex_cls, "SynthYellow_Dif", tex_payload);

        // Parent MIC holding TextureParameterValues = [{ ParameterName = "p_Diffuse", ParameterValue = tex_exp }]
        let mut param_struct = Vec::new();
        param_struct.extend(pb.name_tag("ParameterName", "p_Diffuse"));
        param_struct.extend(pb.object_tag("ParameterValue", tex_exp));
        param_struct.extend(pb.none());
        let mut parent_payload = vec![0u8; 4];
        parent_payload.extend(pb.array_tag("TextureParameterValues", 1, &param_struct));
        parent_payload.extend(pb.none());
        let parent_exp = pb.add_export(mic_cls, "Mati_SynthParent", parent_payload);

        // Child MIC overriding no texture parameters, pointing Parent -> Mati_SynthParent
        let mut child_payload = vec![0u8; 4];
        child_payload.extend(pb.object_tag("Parent", parent_exp));
        child_payload.extend(pb.none());
        let _child_exp = pb.add_export(mic_cls, "Mati_SynthChild", child_payload);

        // Cyclic pair: CycleA -> CycleB -> CycleA
        let cycle_a = pb.next_export();
        let cycle_b = cycle_a + 1;
        let mut cyc_a_payload = vec![0u8; 4];
        cyc_a_payload.extend(pb.object_tag("Parent", cycle_b));
        cyc_a_payload.extend(pb.none());
        pb.add_export(mic_cls, "Mati_CycleA", cyc_a_payload);
        let mut cyc_b_payload = vec![0u8; 4];
        cyc_b_payload.extend(pb.object_tag("Parent", cycle_a));
        cyc_b_payload.extend(pb.none());
        pb.add_export(mic_cls, "Mati_CycleB", cyc_b_payload);

        let raw = pb.build();
        let pkg = Package::from_bytes(
            PathBuf::from("SynthMats.upk"),
            "SynthMats".to_string(),
            &raw,
        )
        .expect("valid synth mat pkg");

        let child_mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![SkinSection::new(0, 0, 10)],
                vec!["Mati_SynthChild".to_string()],
            ),
            Vec::new(),
            vec!["Mati_SynthChild".to_string()],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );
        let (w, h, rgba) =
            extract_diffuse_for_skeletal_mesh(&pkg, &child_mesh, None).expect("resolved via parent");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[245, 210, 20, 255], "BGRA decoded to RGBA");

        let cyclic_mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![SkinSection::new(0, 0, 10)],
                vec!["Mati_CycleA".to_string()],
            ),
            Vec::new(),
            vec!["Mati_CycleA".to_string()],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );
        assert!(extract_diffuse_for_skeletal_mesh(&pkg, &cyclic_mesh, None).is_none());
    }

    #[test]
    fn extract_material_diffuses_resolves_distinct_per_slot_textures_and_role_overrides() {
        let mut pb = PackageBuilder::new_empty();
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mic_cls = pb.add_import("Engine", "Class", 0, "MaterialInstanceConstant");

        let add_inline_tex = |pb: &mut PackageBuilder, name: &str, bgra: [u8; 4]| -> i32 {
            let mut tex_payload = vec![0u8; 4];
            tex_payload.extend(pb.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
            tex_payload.extend(pb.none());
            tex_payload.extend([0u8; 16]);
            tex_payload.extend(1i32.to_le_bytes());
            tex_payload.extend(0u32.to_le_bytes());
            tex_payload.extend(16u32.to_le_bytes());
            tex_payload.extend(16u32.to_le_bytes());
            tex_payload.extend(0u32.to_le_bytes());
            for _ in 0..4 {
                tex_payload.extend(bgra);
            }
            tex_payload.extend(2u32.to_le_bytes());
            tex_payload.extend(2u32.to_le_bytes());
            pb.add_export(tex_cls, name, tex_payload)
        };
        let add_mic = |pb: &mut PackageBuilder, name: &str, tex_exp: i32| -> i32 {
            let mut param_struct = Vec::new();
            param_struct.extend(pb.name_tag("ParameterName", "p_Diffuse"));
            param_struct.extend(pb.object_tag("ParameterValue", tex_exp));
            param_struct.extend(pb.none());
            let mut payload = vec![0u8; 4];
            payload.extend(pb.array_tag("TextureParameterValues", 1, &param_struct));
            payload.extend(pb.none());
            pb.add_export(mic_cls, name, payload)
        };

        // BGRA pixels on disk -> decoded RGBA:
        // Body: blue-tinted (R=30, G=90, B=210, A=255)
        // Head: warm peach (R=235, G=180, B=140, A=255)
        // OverrideHead: green-tinted (R=60, G=220, B=80, A=255)
        let body_tex = add_inline_tex(&mut pb, "SynthNpc_Body_Dif", [210, 90, 30, 255]);
        let head_tex = add_inline_tex(&mut pb, "SynthNpc_Head_Dif", [140, 180, 235, 255]);
        let ov_head_tex = add_inline_tex(&mut pb, "SynthNpc_HeadOv_Dif", [80, 220, 60, 255]);

        add_mic(&mut pb, "Mati_SynthNpc_Body", body_tex);
        add_mic(&mut pb, "Mati_SynthNpc_Head", head_tex);
        add_mic(&mut pb, "Mati_SynthNpc_HeadOverride", ov_head_tex);

        let raw = pb.build();
        let pkg = Package::from_bytes(
            PathBuf::from("SynthMultiMat.upk"),
            "SynthMultiMat".to_string(),
            &raw,
        )
        .expect("valid synth multi-mat pkg");

        // 3-slot mesh: slot 0 = Head, slot 1 = Body (dominant), slot 2 = MissingAccessory.
        let mat_paths = vec![
            "Mati_SynthNpc_Head".to_string(),
            "Mati_SynthNpc_Body".to_string(),
            "Mati_SynthNpc_Missing".to_string(),
        ];
        let mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![
                    SkinSection::new(0, 0, 500),
                    SkinSection::new(1, 1500, 3000),
                    SkinSection::new(2, 10500, 100),
                ],
                mat_paths.clone(),
            ),
            Vec::new(),
            mat_paths,
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );

        let mut cache = DetMap::new();
        let per_slot = extract_material_diffuses_for_skeletal_mesh_cached(
            &[&pkg],
            &mesh,
            &["Mati_SynthNpc_Body", "Mati_SynthNpc_HeadOverride"],
            None,
            &mut cache,
        );
        assert_eq!(per_slot.len(), 3);
        let head_rgba = per_slot[0].as_ref().expect("slot 0 head override resolved");
        let body_rgba = per_slot[1].as_ref().expect("slot 1 body resolved");
        assert!(per_slot[2].is_none(), "missing slot 2 stays None");
        assert_eq!(&head_rgba.2[0..4], &[60, 220, 80, 255], "head slot prefers head override");
        assert_eq!(&body_rgba.2[0..4], &[30, 90, 210, 255], "body slot keeps body diffuse");
        assert_ne!(head_rgba.2, body_rgba.2, "head and body slots must resolve distinct textures");

        // Without head override, slot 0 falls back cleanly to its own Head material (NOT Body!).
        let per_slot_no_head_ov = extract_material_diffuses_for_skeletal_mesh_cached(
            &[&pkg],
            &mesh,
            &["Mati_SynthNpc_Body"],
            None,
            &mut cache,
        );
        assert_eq!(
            &per_slot_no_head_ov[0].as_ref().unwrap().2[0..4],
            &[235, 180, 140, 255],
            "head slot must not be overwritten by body-only override"
        );
        assert_eq!(
            &per_slot_no_head_ov[1].as_ref().unwrap().2[0..4],
            &[30, 90, 210, 255]
        );
    }

    #[test]
    fn multi_material_slot_ranking_prefers_dominant_triangle_section_and_overrides() {
        let mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![
                    SkinSection::new(0, 0, 3703),
                    SkinSection::new(1, 11109, 11002),
                ],
                vec!["Synth.HeadMat".to_string(), "Synth.BodyMat".to_string()],
            ),
            Vec::new(),
            vec!["Synth.HeadMat".to_string(), "Synth.BodyMat".to_string()],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );

        let ranked_default = ranked_mesh_material_paths(&mesh, &[]);
        assert_eq!(ranked_default, vec!["Synth.BodyMat", "Synth.HeadMat"]);

        let ranked_override = ranked_mesh_material_paths(&mesh, &["Synth.BossOverrideMat"]);
        assert_eq!(
            ranked_override,
            vec!["Synth.BossOverrideMat", "Synth.BodyMat", "Synth.HeadMat"]
        );
    }

    #[test]
    fn utf8_multibyte_map_stems_and_extreme_or_non_finite_mesh_bounds_never_panic_or_overflow() {
        // Multi-byte UTF-8 strings where `len() - 4` or `len() - 2` falls inside a char must never panic.
        assert_eq!(normalize_map_base_stem("€abc"), "€abc");
        assert_eq!(normalize_map_base_stem("€"), "€");
        assert_eq!(normalize_map_base_stem("€Map_P.UPK"), "€Map");
        assert!(!ends_with_ascii_ignore_case("€abc", ".upk"));
        assert!(ends_with_ascii_ignore_case("€abc.UPK", ".upk"));

        // Non-empty mesh with NaN/Inf plus extreme finite vertices must produce finite bounds.
        let bone = Bone::new("Root", None, BoneTransform::IDENTITY);
        let inf = vec![Influence::new(0, 1.0)];
        let extreme = SkeletalMesh::new(
            vec![bone],
            vec![
                SkinVertex::new([0.0, 0.0, f32::NAN], [0.0, 0.0], 0, inf.clone()),
                SkinVertex::new([0.0, 0.0, -f32::MAX], [0.0, 0.0], 1, inf.clone()),
                SkinVertex::new([0.0, 0.0, f32::MAX], [0.0, 0.0], 2, inf),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let (gz, h) = compute_mesh_vertical_bounds(&extreme, 0.0, 0.0);
        assert!(gz.is_finite() && h.is_finite());

        // Extreme fallback bounds also stay finite instead of overflowing to +/-inf.
        let empty = SkeletalMesh::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (fgz, fh) = compute_mesh_vertical_bounds(&empty, -f32::MAX, f32::MAX);
        assert_eq!((fgz, fh), (0.0, 0.0));
    }

    #[test]
    #[ignore = "requires a local Borderlands 2 installation (OW_BL2_ROOT or Steam default)"]
    fn real_install_loads_opening_story_cast_meshes_and_clips() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let Some(cooked) = install::cooked_folder(&root).ok().flatten() else {
            eprintln!(
                "[STORY-A3] Skipping real-install check: Borderlands 2 CookedPCConsole not found under {}",
                root.display()
            );
            return;
        };

        let target_cast = [
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::BullymongMonglet,
            StoryActorArchetype::BullymongAdult,
            StoryActorArchetype::BanditPsycho,
            StoryActorArchetype::BanditMarauder,
            StoryActorArchetype::BossKnuckleDragger,
            StoryActorArchetype::BossBoom,
            StoryActorArchetype::BossBewm,
            StoryActorArchetype::BossCaptainFlynt,
            StoryActorArchetype::SirHammerlock,
            StoryActorArchetype::SkagPup,
            StoryActorArchetype::Marcus,
            StoryActorArchetype::Scooter,
        ];

        let loaded = load_story_cast_for_map(&cooked, "Glacial_P", &target_cast);

        for &arch in &target_cast {
            let asset = loaded
                .get(&arch)
                .unwrap_or_else(|| panic!("failed to load opening cast archetype {arch:?}"));
            let verts = asset.mesh.mesh.vertices.len();
            let tris = asset.mesh.mesh.triangle_count();
            let bones = asset.mesh.mesh.bones.len();
            let tex_desc = match &asset.diffuse_rgba {
                Some((w, h, bytes)) => format!("{w}x{h} ({} bytes)", bytes.len()),
                None => "NONE".to_string(),
            };
            let roles: Vec<String> = asset
                .clips
                .iter()
                .map(|(role, clip)| format!("{role:?}:{}({}f)", clip.name, clip.sequence.frame_count))
                .collect();
            let resolved_slots = asset
                .material_diffuses
                .iter()
                .filter(|d| d.is_some())
                .count();
            let mut distinct_hashes: DetSet<(u32, u32, usize, Vec<u8>)> = DetSet::new();
            for slot in asset.material_diffuses.iter().flatten() {
                let sample: Vec<u8> = slot.2.iter().take(64).copied().collect();
                distinct_hashes.insert((slot.0, slot.1, slot.2.len(), sample));
            }
            let min_z_i = asset.ground_offset_z_uu as i32;
            let height_i = asset.bounds_height_uu as i32;

            eprintln!(
                "[STORY-A3] {:<18} | pkg={:<25} | mesh={:<45} | verts={:<5} tris={:<5} bones={:<3} | diffuse={:<22} | slots={}/{} (distinct={}) | z_min={:<4} h={:<4} | clips={} [{}]",
                arch.display_name(),
                asset.package_name,
                asset.mesh_export,
                verts,
                tris,
                bones,
                tex_desc,
                resolved_slots,
                asset.material_diffuses.len(),
                distinct_hashes.len(),
                min_z_i,
                height_i,
                asset.clips.len(),
                roles.join(", "),
            );

            assert!(verts > 0, "{arch:?} must have decoded vertices");
            assert!(tris > 0, "{arch:?} must have decoded triangles");
            assert!(bones > 0, "{arch:?} must have decoded bones");
            assert!(
                asset.bounds_height_uu > 10.0,
                "{arch:?} bounds_height_uu too small: {}",
                asset.bounds_height_uu
            );
            assert!(
                asset.diffuse_rgba.is_some(),
                "{arch:?} must decode a real diffuse texture"
            );
            assert!(
                asset.clips.contains_key(&StoryAnimRole::Idle),
                "{arch:?} must bind an Idle clip"
            );
            assert!(
                asset.clips.contains_key(&StoryAnimRole::Move),
                "{arch:?} must bind a Move clip"
            );
            if !arch.is_friendly_npc() {
                assert!(
                    asset.clips.contains_key(&StoryAnimRole::Attack),
                    "{arch:?} enemy/boss must bind an Attack clip"
                );
                assert!(
                    asset.clips.contains_key(&StoryAnimRole::Death),
                    "{arch:?} enemy/boss must bind a Death clip"
                );
            }
        }
        assert_eq!(loaded.len(), target_cast.len());
    }

    #[test]
    fn align_root_track_conjugates_inverted_non_identity_root_and_preserves_identity_root() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        // 1. Synthetic non-identity axis-conversion root (like Claptrap's Bone_ROOT = [0.5, -0.5, 0.5, -0.5])
        // with clip track 0 in the conjugate convention ([0.5, -0.5, 0.5, +0.5]).
        let non_id_mesh = SkeletalMesh::new(
            vec![Bone::new(
                "SynthAxisRoot",
                None,
                BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
            )],
            vec![SkinVertex::new(
                [0.0, 0.0, 100.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(0, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let mut inverted_clip = BoundClip::new(
            "SynthIdle",
            30.0,
            2,
            vec![Some(vec![
                BoneTransform::new([0.5, -0.5, 0.5, 0.5], [0.0, 0.0, 0.0]),
                BoneTransform::new([0.5, -0.5, 0.5, 0.5], [1.0, 0.0, 0.0]),
            ])],
        );
        assert!(
            align_root_track_to_bind_convention(&non_id_mesh, &mut inverted_clip),
            "inverted non-identity root clip must be conjugated"
        );
        for key in inverted_clip.tracks[0].as_ref().unwrap() {
            assert_eq!(key.rotation, [-0.5, 0.5, -0.5, 0.5]);
        }
        // Calling again is strictly idempotent.
        assert!(
            !align_root_track_to_bind_convention(&non_id_mesh, &mut inverted_clip),
            "already-aligned root clip must not be re-conjugated"
        );

        // 2. Identity-root skeleton (`[0, 0, 0, -1]`) with a rotated clip must never be altered.
        let id_mesh = SkeletalMesh::new(
            vec![Bone::new(
                "SynthIdentityRoot",
                None,
                BoneTransform::new([0.0, 0.0, 0.0, -1.0], [0.0, 0.0, 0.0]),
            )],
            vec![SkinVertex::new(
                [0.0, 0.0, 100.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(0, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let orig_rot = [0.0, 0.0, 0.70710677, 0.70710677];
        let mut id_clip = BoundClip::new(
            "SynthTurn",
            30.0,
            1,
            vec![Some(vec![BoneTransform::new(orig_rot, [0.0, 0.0, 0.0])])],
        );
        assert!(
            !align_root_track_to_bind_convention(&id_mesh, &mut id_clip),
            "identity-root skeleton clip must remain untouched"
        );
        assert_eq!(id_clip.tracks[0].as_ref().unwrap()[0].rotation, orig_rot);

        // 3. 90-deg X-pitch bind root with a conjugated clip rotating 120..180 deg around world Z:
        //    mean quaternion dot drops below 0.85, yet yaw-invariant up alignment must conjugate it
        //    upright (and stay idempotent afterwards).
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let bind_x90 = [s as f32, 0.0, 0.0, s as f32];
        let x90_mesh = SkeletalMesh::new(
            vec![Bone::new(
                "SynthBeastRoot",
                None,
                BoneTransform::new(bind_x90, [0.0, 0.0, 0.0]),
            )],
            vec![SkinVertex::new(
                [0.0, 0.0, 100.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(0, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let bind_x90_f64 = [s, 0.0, 0.0, s];
        let mut yaw_turn_keys = Vec::new();
        for deg in [120.0_f64, 150.0, 180.0, 210.0] {
            let half = 0.5 * deg.to_radians();
            let q_yaw = [0.0, 0.0, ow_core::num::sin_f64(half), ow_core::num::cos_f64(half)];
            let upright = quat_mul_f64(q_yaw, bind_x90_f64);
            let stored_conj = quat_conj_f64(upright);
            yaw_turn_keys.push(BoneTransform::new(
                [
                    stored_conj[0] as f32,
                    stored_conj[1] as f32,
                    stored_conj[2] as f32,
                    stored_conj[3] as f32,
                ],
                [0.0, 0.0, 0.0],
            ));
        }
        let mut turn_clip = BoundClip::new("SynthTurnShot", 30.0, 4, vec![Some(yaw_turn_keys)]);
        assert!(
            align_root_track_to_bind_convention(&x90_mesh, &mut turn_clip),
            "conjugated 90-deg-X root clip with large Z-yaw turns must be conjugated upright"
        );
        let lup = quat_rotate_vec_f64(quat_conj_f64(bind_x90_f64), [0.0, 0.0, 1.0]);
        for key in turn_clip.tracks[0].as_ref().unwrap() {
            let q = normalize_quat_f64(key.rotation).expect("unit quat");
            let up = quat_rotate_vec_f64(q, lup);
            assert!(
                up[2] > 0.99,
                "aligned root key must keep mesh up along +Z across full yaw turns, got {up:?}"
            );
        }
        assert!(
            !align_root_track_to_bind_convention(&x90_mesh, &mut turn_clip),
            "re-running align_root_track_to_bind_convention on upright yaw-turn clip must be a no-op"
        );
    }

    #[test]
    fn title_track_matches_only_its_hinted_set_and_never_combat() {
        let hints = &["Synthetic.Anim_Titan"];
        assert!(title_card_candidate("synthetic.anim_titan", "TitleCard_Titan", hints));
        assert!(title_card_candidate("synthetic.anim_titan", "Titan_Titlecard", hints));
        assert!(!title_card_candidate("synthetic.anim_titan", "Shot_1", hints));
        assert!(!title_card_candidate("synthetic.anim_titan", "Titlecard_Other", hints));
        assert!(!title_card_candidate("synthetic.anim_titan", "Other_Titlecard", hints));
        assert!(!title_card_candidate("synthetic.anim_titan", "_Titlecard", hints));
        assert!(!title_card_candidate("other.anim_titan", "Titlecard_Titan", hints));
        assert!(!title_card_candidate("other.anim_titan", "Titan_Titlecard", hints));
        assert_eq!(classify_story_anim_role("Titlecard_Titan"), None);
        assert_eq!(classify_story_anim_role("Titan_Titlecard"), None);
        assert!(!StoryAnimRole::ALL.contains(&StoryAnimRole::TitleCard));
    }

    #[test]
    fn title_card_suffix_matches_southern_shelf_sets_and_partner_variants() {
        // Synthetic doubled-root shared set (mirrors Anim_BoomBoom carrying BoomBoom & LittleBoom).
        let twin_hints = &["Synthetic.Anim_TwinTwin"];
        assert!(title_card_candidate("synthetic.anim_twintwin", "TwinTwin_Titlecard", twin_hints));
        assert!(title_card_candidate("synthetic.anim_twintwin", "MiniTwin_Titlecard", twin_hints));
        assert!(!title_card_candidate("synthetic.anim_twintwin", "Other_Titlecard", twin_hints));
        assert!(!title_card_candidate("synthetic.anim_twintwin", "Titlecard_Other", twin_hints));
        assert!(!title_card_candidate("other.anim_twintwin", "TwinTwin_Titlecard", twin_hints));

        // Southern Shelf archetypes wire the dedicated Anim_SouthernShelf sets and match their
        // cooked `*_Titlecard` clips without matching unrelated subjects or mismatched sets.
        let boom_hints = StoryActorArchetype::BossBoom.mesh_search_hints().anim_sets;
        let bewm_hints = StoryActorArchetype::BossBewm.mesh_search_hints().anim_sets;
        let flynt_hints = StoryActorArchetype::BossCaptainFlynt.mesh_search_hints().anim_sets;
        let hammer_hints = StoryActorArchetype::SirHammerlock.mesh_search_hints().anim_sets;
        let clap_hints = StoryActorArchetype::Claptrap.mesh_search_hints().anim_sets;

        assert!(boom_hints.contains(&"Anim_SouthernShelf.Anim_BoomBoom"));
        assert!(bewm_hints.contains(&"Anim_SouthernShelf.Anim_BoomBoom"));
        assert!(flynt_hints.contains(&"Anim_SouthernShelf.Anim_Flynt"));
        assert!(hammer_hints.contains(&"Anim_SouthernShelf.Anim_Hammerlock"));
        assert!(clap_hints.contains(&"Anim_SouthernShelf.Anim_Claptrap"));

        assert!(title_card_candidate(
            "anim_southernshelf.anim_boomboom",
            "BoomBoom_Titlecard",
            boom_hints,
        ));
        assert!(title_card_candidate(
            "anim_southernshelf.anim_boomboom",
            "LittleBoom_Titlecard",
            bewm_hints,
        ));
        assert!(title_card_candidate(
            "anim_southernshelf.anim_flynt",
            "Flynt_Titlecard",
            flynt_hints,
        ));
        assert!(title_card_candidate(
            "anim_southernshelf.anim_hammerlock",
            "Hammerlock_Titlecard",
            hammer_hints,
        ));
        assert!(title_card_candidate(
            "anim_southernshelf.anim_claptrap",
            "Claptrap_Titlecard",
            clap_hints,
        ));
        assert!(!title_card_candidate(
            "anim_southernshelf.anim_flynt",
            "Hammerlock_Titlecard",
            flynt_hints,
        ));
        assert!(!title_card_candidate(
            "anim_southernshelf.anim_flynt",
            "Flynt_Titlecard",
            boom_hints,
        ));
        for clip in [
            "BoomBoom_Titlecard",
            "LittleBoom_Titlecard",
            "Flynt_Titlecard",
            "Hammerlock_Titlecard",
        ] {
            assert_eq!(
                classify_story_anim_role(clip),
                None,
                "{clip} must never classify as a combat/gameplay role"
            );
        }
    }

    #[test]
    fn stabilize_cinematic_root_xy_drift_pins_large_root_motion_and_preserves_small_sway() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let mesh = SkeletalMesh::new(
            vec![Bone::new(
                "SynthRoot",
                None,
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 10.0]),
            )],
            vec![SkinVertex::new(
                [0.0, 0.0, 10.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(0, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );

        // Large horizontal root drift (220 uu) -> pinned to bind XY while preserving relative Z bounce.
        let mut drifting = BoundClip::new(
            "ClaptrapIntro",
            30.0,
            2,
            vec![Some(vec![
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [100.0, -50.0, 20.0]),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [320.0, 40.0, 26.0]),
            ])],
        );
        let mut cinematic = drifting.clone();
        assert!(rebase_root_motion(&mesh, &mut cinematic, true));
        let keys = cinematic.tracks[0].as_ref().unwrap();
        assert_eq!(keys[0].translation, [0.0, 0.0, 10.0]);
        assert_eq!(keys[1].translation, [220.0, 90.0, 16.0]);
        assert!(stabilize_cinematic_root_xy_drift(&mesh, &mut drifting));
        let keys = drifting.tracks[0].as_ref().unwrap();
        assert_eq!(keys[0].translation, [0.0, 0.0, 10.0]);
        assert_eq!(keys[1].translation, [0.0, 0.0, 16.0]);

        // Small local sway (12 uu <= 48 uu) -> untouched.
        let mut subtle = BoundClip::new(
            "Claptrap_Introduction",
            30.0,
            2,
            vec![Some(vec![
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 10.0]),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, -6.0, 11.0]),
            ])],
        );
        assert!(!stabilize_cinematic_root_xy_drift(&mesh, &mut subtle));
        assert_eq!(subtle.tracks[0].as_ref().unwrap()[1].translation, [12.0, -6.0, 11.0]);

        // Axis-converted child bone (like Skel_ClapTrap Bone_ROOT=[0.5,-0.5,0.5,-0.5] + Bone_WheelFulcrum):
        // local -Y is UE3 +Z vertical bounce; local X/Z are UE3 horizontal ground motion.
        let maya_mesh = SkeletalMesh::new(
            vec![
                Bone::new(
                    "Bone_ROOT",
                    None,
                    BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    "Bone_WheelFulcrum",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
                ),
            ],
            vec![SkinVertex::new(
                [0.0, 0.0, 10.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(1, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let mut child_drift = BoundClip::new(
            "ClaptrapIntro",
            30.0,
            2,
            vec![
                Some(vec![
                    BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
                    BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
                ]),
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-450.0, -2.0, 80.0]),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [20.0, -8.0, -10.0]),
                ]),
            ],
        );
        assert!(stabilize_cinematic_root_xy_drift(&maya_mesh, &mut child_drift));
        let child_keys = child_drift.tracks[1].as_ref().unwrap();
        // Horizontal local X/Z zeroed; vertical local -Y bounce delta (-8 - (-2) = -6) preserved.
        assert!(child_keys[0].translation[0].abs() < 1e-4);
        assert!(child_keys[0].translation[1].abs() < 1e-4);
        assert!(child_keys[0].translation[2].abs() < 1e-4);
        assert!(child_keys[1].translation[0].abs() < 1e-4);
        assert!((child_keys[1].translation[1] - (-6.0)).abs() < 1e-4);
        assert!(child_keys[1].translation[2].abs() < 1e-4);

        // Non-unit root quaternion (2x scaled) must normalize cleanly without distorting Z bounce;
        // zero-length root quaternion must safely return false without mutating keys.
        let mut scaled_mesh = maya_mesh.clone();
        scaled_mesh.bones[0].bind.rotation = [1.0, -1.0, 1.0, -1.0];
        let mut scaled_drift = BoundClip::new(
            "ClaptrapIntro",
            30.0,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-450.0, -2.0, 80.0]),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [20.0, -8.0, -10.0]),
                ]),
            ],
        );
        assert!(stabilize_cinematic_root_xy_drift(&scaled_mesh, &mut scaled_drift));
        let sk = scaled_drift.tracks[1].as_ref().unwrap();
        assert!((sk[1].translation[1] - (-6.0)).abs() < 1e-4);
        assert!(sk[1].translation[0].abs() < 1e-4 && sk[1].translation[2].abs() < 1e-4);

        let mut zero_mesh = maya_mesh;
        zero_mesh.bones[0].bind.rotation = [0.0, 0.0, 0.0, 0.0];
        let mut zero_clip = scaled_drift;
        assert!(!stabilize_cinematic_root_xy_drift(&zero_mesh, &mut zero_clip));
    }

    #[test]
    fn rebase_root_motion_cancels_baked_matinee_yaw_and_anchors_cliff_elevation() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        // 1. Axis-converted child bone (Bone_ROOT=[0.5,-0.5,0.5,-0.5] + Bone_WheelFulcrum) with
        //    a baked +90 deg mesh-Z Matinee yaw (local -Y = [0, -FRAC_1_SQRT_2, 0, FRAC_1_SQRT_2])
        //    and forward locomotion along mesh +Y (local -X = -100 uu).
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let maya_mesh = SkeletalMesh::new(
            vec![
                Bone::new(
                    "Bone_ROOT",
                    None,
                    BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    "Bone_WheelFulcrum",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
                ),
            ],
            vec![SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)])],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        // Frame 0: baked +90 deg mesh-Z yaw. Frame 1: same heading, moved 100 uu along mesh +Y (local -X).
        let baked_yaw_q = [0.0, -s, 0.0, s];
        let mut intro_clip = BoundClip::new(
            "SynthIntroYaw",
            30.0,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new(baked_yaw_q, [0.0, 0.0, 0.0]),
                    BoneTransform::new(baked_yaw_q, [-100.0, 0.0, 0.0]),
                ]),
            ],
        );
        assert!(rebase_root_motion(&maya_mesh, &mut intro_clip, true));
        let keys = intro_clip.tracks[1].as_ref().unwrap();
        // Frame 0 rotation must now be identity (facing mesh +X forward instead of sideways).
        assert!(keys[0].rotation[0].abs() < 1e-4 && keys[0].rotation[1].abs() < 1e-4 && keys[0].rotation[2].abs() < 1e-4);
        assert!((keys[0].rotation[3].abs() - 1.0).abs() < 1e-4);
        // Frame 1 relative motion rotated into rebased mesh +X forward -> local +Z = +100 uu!
        assert!(keys[1].translation[0].abs() < 1e-3, "local X should be ~0, got {:?}", keys[1].translation);
        assert!(keys[1].translation[1].abs() < 1e-3, "local Y should be ~0, got {:?}", keys[1].translation);
        assert!((keys[1].translation[2] - 100.0).abs() < 1e-3, "local +Z (mesh +X) should be +100, got {:?}", keys[1].translation);

        // 2. Anchored mode (`cinematic = false`, used by `TitleCard`) pins both large root XY
        //    and huge cliff-drop vertical Z (> 96 uu) on child Hips back to bind height.
        let boss_mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new("Hips", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 90.0])),
            ],
            vec![SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)])],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        let mut title_clip = BoundClip::new(
            "TitleCard_Synth",
            30.0,
            2,
            vec![
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-250.0, 420.0, 0.0]),
                ]),
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1600.0]),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 620.0]),
                ]),
            ],
        );
        assert!(rebase_root_motion(&boss_mesh, &mut title_clip, false));
        let root_keys = title_clip.tracks[0].as_ref().unwrap();
        let hip_keys = title_clip.tracks[1].as_ref().unwrap();
        assert_eq!(root_keys[1].translation, [0.0, 0.0, 0.0]);
        assert_eq!(hip_keys[0].translation, [0.0, 0.0, 90.0]);
        assert_eq!(hip_keys[1].translation, [0.0, 0.0, 90.0]);
    }

    #[test]
    fn base_material_rejects_simple_reflect_skybox_and_reads_cooked_tail_and_sibling_fallback() {
        use ow_package::testkit::words;

        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mat_cls = pb.add_import("Engine", "Class", 0, "Material");
        let expr_cls = pb.add_import("Engine", "Class", 0, "MaterialExpressionTextureSampleParameter2D");
        let pkg_cls = pb.add_import("Core", "Class", 0, "Package");

        let add_in = |pb: &mut PackageBuilder, cls: i32, outer: i32, name: &str, payload: Vec<u8>| -> i32 {
            let e = pb.add_export(cls, name, payload);
            pb.set_outer(e, outer);
            e
        };

        // Synthetic outer groups: SynthGroup.Materials + SynthGroup.Textures + Prop_Skybox
        let grp = pb.add_export(pkg_cls, "SynthGroup", Vec::new());
        let mats_grp = add_in(&mut pb, pkg_cls, grp, "Materials", Vec::new());
        let texs_grp = add_in(&mut pb, pkg_cls, grp, "Textures", Vec::new());
        let sky_grp = pb.add_export(pkg_cls, "Prop_Skybox", Vec::new());

        let sky_tex = add_in(&mut pb, tex_cls, sky_grp, "R2Tex_SnowTempCubeStaticNegY", vec![0u8; 4]);
        let pile_dif = add_in(&mut pb, tex_cls, texs_grp, "SynthPile_Dif", vec![0u8; 4]);
        let pile_nrm = add_in(&mut pb, tex_cls, texs_grp, "SynthPile_Nrm", vec![0u8; 4]);
        let sib_dif = add_in(&mut pb, tex_cls, texs_grp, "SynthSib_Dif", vec![0u8; 4]);
        let sib_nrm = add_in(&mut pb, tex_cls, texs_grp, "SynthSib_Nrm", vec![0u8; 4]);
        let _ = (sib_dif, sib_nrm);

        // Surviving expression: P_SimpleReflect -> R2Tex_SnowTempCubeStaticNegY
        let mut expr_payload = vec![0u8; 4];
        expr_payload.extend(pb.name_tag("ParameterName", "P_SimpleReflect"));
        expr_payload.extend(pb.object_tag("Texture", sky_tex));
        expr_payload.extend(pb.none());
        let reflect_expr = pb.add_export(expr_cls, "MatExpr_Reflect", expr_payload);

        // 1. Base Material with P_SimpleReflect expression + cooked FMaterialResource tail referencing
        //    sky_tex, pile_dif, pile_nrm (mirroring Mat_BullymongPile's cooked structure).
        let mut mat_payload = vec![0u8; 4];
        mat_payload.extend(pb.array_tag("Expressions", 1, &reflect_expr.to_le_bytes()));
        mat_payload.extend(pb.none());
        // Cooked FMaterialResource prefix: 2 empty arrays (0, 0), resource int (0), GUID (16B), resource int (0),
        // texture reference count = 3, refs = [sky_tex, pile_dif, pile_nrm].
        mat_payload.extend(words(&[0, 0, 0, 0, 0, 0, 0, 0, 3]));
        mat_payload.extend(sky_tex.to_le_bytes());
        mat_payload.extend(pile_dif.to_le_bytes());
        mat_payload.extend(pile_nrm.to_le_bytes());
        let _ = add_in(&mut pb, mat_cls, mats_grp, "Mat_SynthPile", mat_payload);

        // 2. Base Material with ONLY P_SimpleReflect and empty tail -> sibling fallback finds SynthSib_Dif/Nrm.
        let mut sib_mat_payload = vec![0u8; 4];
        sib_mat_payload.extend(pb.array_tag("Expressions", 1, &reflect_expr.to_le_bytes()));
        sib_mat_payload.extend(pb.none());
        let _ = add_in(&mut pb, mat_cls, mats_grp, "Mat_SynthSib", sib_mat_payload);

        let pkg = Package::from_decoded(Default::default(), "SynthMatTest.upk".into(), pb.build())
            .expect("synthetic material package");

        assert_eq!(
            classify_diffuse_param("P_SimpleReflect"),
            DiffuseParamMatch::ExplicitlyNonDiffuse
        );
        assert_eq!(diffuse_tex_path_priority("Prop_Skybox.R2Tex_SnowTempCubeStaticNegY"), None);

        let dif = resolve_diffuse_texture_path_from_material(&[&pkg], "SynthGroup.Materials.Mat_SynthPile")
            .expect("cooked tail diffuse");
        assert!(dif.ends_with("SynthPile_Dif"), "expected SynthPile_Dif, got {dif}");
        let nrm = resolve_normal_texture_path_from_material(&[&pkg], "SynthGroup.Materials.Mat_SynthPile")
            .expect("cooked tail normal");
        assert!(nrm.ends_with("SynthPile_Nrm"), "expected SynthPile_Nrm, got {nrm}");

        let sdif = resolve_diffuse_texture_path_from_material(&[&pkg], "SynthGroup.Materials.Mat_SynthSib")
            .expect("sibling diffuse fallback");
        assert!(sdif.ends_with("SynthSib_Dif"), "expected SynthSib_Dif, got {sdif}");
        let snrm = resolve_normal_texture_path_from_material(&[&pkg], "SynthGroup.Materials.Mat_SynthSib")
            .expect("sibling normal fallback");
        assert!(snrm.ends_with("SynthSib_Nrm"), "expected SynthSib_Nrm, got {snrm}");
    }

    #[test]
    fn creature_mic_parent_chain_extracts_normal_masks_and_three_zone_colors() {
        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mic_cls = pb.add_import("Engine", "Class", 0, "MaterialInstanceConstant");

        let tex_dif = pb.add_export(tex_cls, "SynthBeast_Dif", vec![0u8; 4]);
        let tex_nrm = pb.add_export(tex_cls, "SynthBeast_Nrm", vec![0u8; 4]);
        let tex_msk = pb.add_export(tex_cls, "SynthBeast_Comp", vec![0u8; 4]);

        let linear_bytes = |r: f32, g: f32, b: f32, a: f32| -> Vec<u8> {
            let mut out = Vec::with_capacity(16);
            for v in [r, g, b, a] {
                out.extend(v.to_le_bytes());
            }
            out
        };
        let vec_entry = |pb: &mut PackageBuilder, name: &str, rgb: [f32; 3]| -> Vec<u8> {
            let mut s = Vec::new();
            s.extend(pb.name_tag("ParameterName", name));
            s.extend(pb.struct_tag("ParameterValue", "LinearColor", &linear_bytes(rgb[0], rgb[1], rgb[2], 1.0)));
            s.extend(pb.none());
            s
        };
        let tex_entry = |pb: &mut PackageBuilder, name: &str, obj: i32| -> Vec<u8> {
            let mut s = Vec::new();
            s.extend(pb.name_tag("ParameterName", name));
            s.extend(pb.object_tag("ParameterValue", obj));
            s.extend(pb.none());
            s
        };
        let sca_entry = |pb: &mut PackageBuilder, name: &str, val: f32| -> Vec<u8> {
            let mut s = Vec::new();
            s.extend(pb.name_tag("ParameterName", name));
            s.extend(pb.float_tag("ParameterValue", val));
            s.extend(pb.none());
            s
        };

        // Parent MIC holds textures + base Zone B/C/D colors.
        let mut parent_texs = Vec::new();
        parent_texs.extend(tex_entry(&mut pb, "p_Diffuse", tex_dif));
        parent_texs.extend(tex_entry(&mut pb, "p_Normal", tex_nrm));
        parent_texs.extend(tex_entry(&mut pb, "p_Masks", tex_msk));
        let mut parent_vecs = Vec::new();
        parent_vecs.extend(vec_entry(&mut pb, "p_ColorD", [0.25, 0.28, 0.32]));
        parent_vecs.extend(vec_entry(&mut pb, "p_AColorMidtone", [0.40, 0.40, 0.40]));
        parent_vecs.extend(vec_entry(&mut pb, "p_BColorMidtone", [0.18, 0.42, 0.78]));
        parent_vecs.extend(vec_entry(&mut pb, "p_CColorMidtone", [0.85, 0.88, 0.92]));
        let mut parent_payload = vec![0u8; 4];
        parent_payload.extend(pb.array_tag("TextureParameterValues", 3, &parent_texs));
        parent_payload.extend(pb.array_tag("VectorParameterValues", 4, &parent_vecs));
        parent_payload.extend(pb.none());
        let parent_exp = pb.add_export(mic_cls, "Mati_SynthCreatureBase", parent_payload);

        // Child MIC overrides Zone A + emissive and inherits textures + Zone B/C/D from parent.
        let mut child_vecs = Vec::new();
        child_vecs.extend(vec_entry(&mut pb, "p_AColorMidtone", [0.92, 0.65, 0.14]));
        child_vecs.extend(vec_entry(&mut pb, "p_AColorHilight", [1.0, 0.82, 0.30]));
        child_vecs.extend(vec_entry(&mut pb, "p_AColorShadow", [0.45, 0.25, 0.05]));
        child_vecs.extend(vec_entry(&mut pb, "p_EmissiveColor", [0.10, 0.80, 1.0]));
        let child_scas = sca_entry(&mut pb, "p_EmissiveScale", 1.5);
        let mut child_payload = vec![0u8; 4];
        child_payload.extend(pb.object_tag("Parent", parent_exp));
        child_payload.extend(pb.array_tag("VectorParameterValues", 4, &child_vecs));
        child_payload.extend(pb.array_tag("ScalarParameterValues", 1, &child_scas));
        child_payload.extend(pb.none());
        pb.add_export(mic_cls, "Mati_SynthBossVariant", child_payload);

        let pkg = Package::from_decoded(Default::default(), "SynthCreature.upk".into(), pb.build())
            .expect("synthetic creature package");

        assert!(
            resolve_diffuse_texture_path_from_material(&[&pkg], "Mati_SynthBossVariant")
                .is_some_and(|p| p.ends_with("SynthBeast_Dif"))
        );
        assert!(
            resolve_normal_texture_path_from_material(&[&pkg], "Mati_SynthBossVariant")
                .is_some_and(|p| p.ends_with("SynthBeast_Nrm"))
        );
        assert!(
            resolve_masks_texture_path_from_material(&[&pkg], "Mati_SynthBossVariant")
                .is_some_and(|p| p.ends_with("SynthBeast_Comp"))
        );
        let colors = resolve_creature_material_colors_from_material(&[&pkg], "Mati_SynthBossVariant")
            .expect("creature colors");
        assert!((colors.d_color[0] - 0.25).abs() < 1e-5);
        assert!((colors.midtone_a[0] - 0.92).abs() < 1e-5, "child overrides parent Zone A");
        assert!((colors.hilight_a[1] - 0.82).abs() < 1e-5);
        assert!((colors.shadow_a[0] - 0.45).abs() < 1e-5);
        assert!((colors.midtone_b[2] - 0.78).abs() < 1e-5, "inherited Zone B from parent");
        assert!((colors.midtone_c[0] - 0.85).abs() < 1e-5, "inherited Zone C from parent");
        assert_eq!(colors.emissive_color, Some([0.10, 0.80, 1.0]));
        assert!((colors.emissive_scale - 1.5).abs() < 1e-5);
    }

    #[test]
    fn linear_masked_base_material_composites_ice_snow_skull_and_ink_without_green_or_blue_artifacts()
    {
        use ow_package::testkit::words;

        let build_tex_payload = |pb: &mut PackageBuilder,
                                 srgb_false: bool,
                                 w: u32,
                                 h: u32,
                                 rgba: &[u8]|
         -> Vec<u8> {
            let mut p = vec![0u8; 4];
            p.extend(pb.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
            if srgb_false {
                p.extend(pb.bool_tag("SRGB", false));
            }
            p.extend(pb.none());
            p.extend_from_slice(&[0u8; 16]);
            p.extend_from_slice(&1u32.to_le_bytes()); // 1 inline mip
            let byte_len = rgba.len() as u32;
            p.extend_from_slice(&0u32.to_le_bytes()); // flags = inline
            p.extend_from_slice(&byte_len.to_le_bytes());
            p.extend_from_slice(&byte_len.to_le_bytes());
            p.extend_from_slice(&0u32.to_le_bytes());
            for px in rgba.chunks_exact(4) {
                // PF_A8R8G8B8 on disk: B, G, R, A
                p.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            p.extend_from_slice(&w.to_le_bytes());
            p.extend_from_slice(&h.to_le_bytes());
            p
        };

        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mat_cls = pb.add_import("Engine", "Class", 0, "Material");
        let vec_expr_cls = pb.add_import("Engine", "Class", 0, "MaterialExpressionVectorParameter");
        let pkg_cls = pb.add_import("Core", "Class", 0, "Package");

        let add_in = |pb: &mut PackageBuilder, cls: i32, outer: i32, name: &str, payload: Vec<u8>| -> i32 {
            let e = pb.add_export(cls, name, payload);
            pb.set_outer(e, outer);
            e
        };

        let grp = pb.add_export(pkg_cls, "SynthLoot", Vec::new());
        let mats_grp = add_in(&mut pb, pkg_cls, grp, "Materials", Vec::new());
        let texs_grp = add_in(&mut pb, pkg_cls, grp, "Textures", Vec::new());

        // 16x16 linear (SRGB=false) 3-channel mask:
        // - Upper ice region (y=0..11): R=107 (neutral), G=142 (flat), B=255 (ice)
        // - Comic ink crack at (2, 2): R=0, G=142, B=255
        // - Embedded bone island at x=10..14, y=4..8: G=210 (bright bone) with dark socket at (12, 6): G=10
        // - Bottom snow skirt (y=12..16): R=107, G=142, B=0 (raw RGB would look olive green!)
        let mut mask_rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u32 {
            for x in 0..16u32 {
                let mut r = 107u8;
                let mut g = 142u8;
                let b = if y >= 12 { 0u8 } else { 255u8 };
                if x == 2 && y == 2 {
                    r = 0;
                }
                if (10..14).contains(&x) && (4..8).contains(&y) {
                    g = if x == 12 && y == 6 { 10 } else { 210 };
                }
                mask_rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        let mask_payload = build_tex_payload(&mut pb, true, 16, 16, &mask_rgba);
        let mask_exp = add_in(&mut pb, tex_cls, texs_grp, "SynthPile_Dif", mask_payload);

        // 2x2 sRGB glacial ice surface texture
        let ice_rgba = [82, 120, 138, 255].repeat(4);
        let ice_payload = build_tex_payload(&mut pb, false, 2, 2, &ice_rgba);
        let ice_exp = add_in(&mut pb, tex_cls, texs_grp, "SynthGlacierIce", ice_payload);

        // 2x2 sRGB snow skirt texture
        let snow_rgba = [212, 218, 224, 255].repeat(4);
        let snow_payload = build_tex_payload(&mut pb, false, 2, 2, &snow_rgba);
        let snow_exp = add_in(&mut pb, tex_cls, texs_grp, "SynthSnow_Dif", snow_payload);

        // 2x2 normal sRGB diffuse texture for passthrough regression check
        let plain_rgba = [180, 90, 40, 255].repeat(4);
        let plain_payload = build_tex_payload(&mut pb, false, 2, 2, &plain_rgba);
        let plain_exp = add_in(&mut pb, tex_cls, texs_grp, "SynthCrate_Dif", plain_payload);

        let linear_bytes = |r: f32, g: f32, b: f32, a: f32| -> Vec<u8> {
            let mut out = Vec::with_capacity(16);
            for v in [r, g, b, a] {
                out.extend(v.to_le_bytes());
            }
            out
        };
        let mut skull_a_payload = vec![0u8; 4];
        skull_a_payload.extend(pb.name_tag("ParameterName", "p_SkullColorA"));
        skull_a_payload.extend(pb.struct_tag(
            "DefaultValue",
            "LinearColor",
            &linear_bytes(0.453, 0.406, 0.368, 1.0),
        ));
        skull_a_payload.extend(pb.none());
        let skull_a_exp = pb.add_export(vec_expr_cls, "MatExpr_SkullA", skull_a_payload);

        let mut skull_b_payload = vec![0u8; 4];
        skull_b_payload.extend(pb.name_tag("ParameterName", "p_SkullColorB"));
        skull_b_payload.extend(pb.struct_tag(
            "DefaultValue",
            "LinearColor",
            &linear_bytes(0.023, 0.044, 0.044, 1.0),
        ));
        skull_b_payload.extend(pb.none());
        let skull_b_exp = pb.add_export(vec_expr_cls, "MatExpr_SkullB", skull_b_payload);

        // Base Material with skull vector params + cooked FMaterialResource tail referencing mask, ice, snow
        let mut expr_bytes = Vec::new();
        expr_bytes.extend(skull_a_exp.to_le_bytes());
        expr_bytes.extend(skull_b_exp.to_le_bytes());
        let mut mat_payload = vec![0u8; 4];
        mat_payload.extend(pb.array_tag("Expressions", 2, &expr_bytes));
        mat_payload.extend(pb.none());
        mat_payload.extend(words(&[0, 0, 0, 0, 0, 0, 0, 0, 3]));
        mat_payload.extend(mask_exp.to_le_bytes());
        mat_payload.extend(ice_exp.to_le_bytes());
        mat_payload.extend(snow_exp.to_le_bytes());
        let _ = add_in(&mut pb, mat_cls, mats_grp, "Mat_SynthPile", mat_payload);

        // Normal sRGB base Material referencing only plain_exp
        let mut plain_mat_payload = vec![0u8; 4];
        plain_mat_payload.extend(pb.none());
        plain_mat_payload.extend(words(&[0, 0, 0, 0, 0, 0, 0, 0, 1]));
        plain_mat_payload.extend(plain_exp.to_le_bytes());
        let _ = add_in(&mut pb, mat_cls, mats_grp, "Mat_SynthCrate", plain_mat_payload);

        let pkg = Package::from_decoded(Default::default(), "SynthMaskedMat.upk".into(), pb.build())
            .expect("synthetic masked material package");

        let dummy_mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![SkinSection::new(0, 0, 10), SkinSection::new(1, 30, 10)],
                vec![
                    "SynthLoot.Materials.Mat_SynthPile".into(),
                    "SynthLoot.Materials.Mat_SynthCrate".into(),
                ],
            ),
            Vec::new(),
            vec![
                "SynthLoot.Materials.Mat_SynthPile".into(),
                "SynthLoot.Materials.Mat_SynthCrate".into(),
            ],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );

        let diffs = extract_material_diffuses_for_skeletal_mesh_from_packages(
            &[&pkg],
            &dummy_mesh,
            &[],
            None,
        );
        assert_eq!(diffs.len(), 2);

        // Slot 0: composited sRGB pile texture (16x16)
        let (w, h, rgba) = diffs[0].as_ref().expect("composited pile diffuse");
        assert_eq!((*w, *h), (16, 16));
        let px_at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * 16 + x) * 4;
            [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
        };
        let ice_px = px_at(5, 5);
        let ink_px = px_at(2, 2);
        let skirt_px = px_at(5, 14);
        let bone_px = px_at(11, 5);
        let socket_px = px_at(12, 6);

        // Ice region must be pale glacial slate (NOT raw saturated blue B=255, R=107!)
        assert!(ice_px[2] < 200, "ice pixel must not be raw B=255 blue: {ice_px:?}");
        assert!(ice_px[2].saturating_sub(ice_px[0]) < 60, "ice pixel not electric blue: {ice_px:?}");
        // Comic ink crack pixel must be noticeably darker than flat ice
        assert!(ink_px[0] * 2 < ice_px[0], "ink crack must darken R: ink={ink_px:?} ice={ice_px:?}");
        // Bottom skirt (B=0) must be bright Arctic snow, NOT olive green!
        assert!(
            skirt_px[0] > 200 && skirt_px[1] > 200 && skirt_px[2] > 200,
            "bottom snow skirt must be crisp snow, not green: {skirt_px:?}"
        );
        // Embedded bone must reflect warm ivory p_SkullColorA (R > B) and dark socket p_SkullColorB
        assert!(bone_px[0] > bone_px[2], "bone highlight should be warm ivory: {bone_px:?}");
        assert!(socket_px[0] < 80 && socket_px[1] < 80, "bone socket should be dark: {socket_px:?}");
        // Zero stray green pixels across the entire composited texture
        for px in rgba.chunks_exact(4) {
            assert!(
                !(px[1] > px[0].saturating_add(40) && px[1] > px[2].saturating_add(40)),
                "unexpected green pixel in composited pile diffuse: {px:?}"
            );
        }

        // Slot 1: ordinary sRGB crate texture must pass through completely unchanged
        let (pw, ph, prgba) = diffs[1].as_ref().expect("plain sRGB diffuse");
        assert_eq!((*pw, *ph), (2, 2));
        assert_eq!(&prgba[0..4], &[180, 90, 40, 255]);
    }

    #[test]
    #[ignore = "requires a local Borderlands 2 installation (OW_BL2_ROOT or Steam default)"]
    fn real_install_bullymong_pile_and_creature_materials_resolve_real_textures_and_palettes() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let Some(cooked) = install::cooked_folder(&root).ok().flatten() else {
            return;
        };
        let glacial_p_path = install::resolve_child(&cooked, "Glacial_P.upk")
            .ok()
            .flatten()
            .expect("Glacial_P.upk");
        let glacial_dyn_path = install::resolve_child(&cooked, "Glacial_Dynamic.upk")
            .ok()
            .flatten()
            .expect("Glacial_Dynamic.upk");
        let gp = Package::load(&glacial_p_path).expect("load Glacial_P");
        let gd = Package::load(&glacial_dyn_path).expect("load Glacial_Dynamic");
        let pkgs: [&Package; 2] = [gp.as_ref(), gd.as_ref()];

        // 1. Mat_BullymongPile must resolve BullymongPile_Dif + BullymongPile_Nrm (NOT R2Tex_SnowTempCubeStaticNegY).
        let pile_dif = resolve_diffuse_texture_path_from_material(
            &pkgs,
            "Prop_Lootables_02.Materials.Mat_BullymongPile",
        )
        .expect("Mat_BullymongPile diffuse");
        let pile_nrm = resolve_normal_texture_path_from_material(
            &pkgs,
            "Prop_Lootables_02.Materials.Mat_BullymongPile",
        )
        .expect("Mat_BullymongPile normal");
        eprintln!("[P3-V1] Mat_BullymongPile: dif={pile_dif} nrm={pile_nrm}");
        assert!(
            pile_dif.to_ascii_lowercase().contains("bullymongpile_dif"),
            "expected BullymongPile_Dif, got {pile_dif}"
        );
        assert!(
            !pile_dif.to_ascii_lowercase().contains("r2tex_")
                && !pile_dif.to_ascii_lowercase().contains("skybox"),
            "must NOT resolve skybox cubemap: {pile_dif}"
        );
        assert!(
            pile_nrm.to_ascii_lowercase().contains("bullymongpile_nrm"),
            "expected BullymongPile_Nrm, got {pile_nrm}"
        );

        // 2. Claptrap, Bullymong, and Knuckle Dragger material slots.
        let clap_nrm = resolve_normal_texture_path_from_material(
            &pkgs,
            "Char_ClapTrap.Materials.Mati_ClapTrapBody",
        )
        .expect("Mati_ClapTrapBody normal");
        eprintln!("[P3-V1] Mati_ClapTrapBody: nrm={clap_nrm}");
        assert!(clap_nrm.to_ascii_lowercase().contains("claptrap_nrm"));

        for mat in [
            "Char_PrimalBeast.Materials.Mati_Bullymong",
            "Char_PrimalBeast.Materials.Mati_KnuckleDragger",
        ] {
            let dif = resolve_diffuse_texture_path_from_material(&pkgs, mat);
            let nrm = resolve_normal_texture_path_from_material(&pkgs, mat);
            let msk = resolve_masks_texture_path_from_material(&pkgs, mat);
            let col = resolve_creature_material_colors_from_material(&pkgs, mat);
            eprintln!("[P3-V1] {mat}: dif={dif:?} nrm={nrm:?} msk={msk:?} colors={col:?}");
            assert!(
                nrm.as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains("primalbeast_nrm")),
                "{mat} normal: {nrm:?}"
            );
            assert!(
                msk.as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains("primalbeast_comp")),
                "{mat} masks: {msk:?}"
            );
            let c = col.unwrap_or_else(|| panic!("{mat} must extract Master_Creature colors"));
            assert!(
                c.midtone_a != [1.0, 1.0, 1.0]
                    || c.midtone_b != [1.0, 1.0, 1.0]
                    || c.midtone_c != [1.0, 1.0, 1.0],
                "{mat} must have non-default 3-zone palette: {c:?}"
            );
        }

        // 3. Full story cast load populates material_normals, material_masks, material_creature_colors.
        let cast = load_story_cast_for_map(
            &cooked,
            "Glacial_P",
            &[
                StoryActorArchetype::Claptrap,
                StoryActorArchetype::BullymongAdult,
                StoryActorArchetype::BossKnuckleDragger,
            ],
        );
        let clap = cast.get(&StoryActorArchetype::Claptrap).expect("Claptrap");
        assert!(clap.material_normals.iter().any(|n| n.is_some()), "Claptrap normal");
        let kd = cast
            .get(&StoryActorArchetype::BossKnuckleDragger)
            .expect("KnuckleDragger");
        assert!(kd.material_normals.iter().any(|n| n.is_some()), "KD normal");
        assert!(kd.material_masks.iter().any(|m| m.is_some()), "KD masks");
        assert!(
            kd.material_creature_colors.iter().any(|c| c.is_some()),
            "KD creature colors"
        );
    }

    #[test]
    fn align_title_card_freeze_heading_faces_plus_x_at_roar_freeze_window_not_frame_zero() {
        use crate::skeletal::{Bone, BoneTransform};

        let rot_z = |deg: f64| -> [f32; 4] {
            let half = 0.5 * deg.to_radians();
            [0.0, 0.0, ow_core::num::sin_f64(half) as f32, ow_core::num::cos_f64(half) as f32]
        };

        // 1. Synthetic beast rig (Root -> Hips -> Head + LJaw + RJaw) mimicking a boss title card
        //    that starts facing +95 deg at frame 0 (approach leap) and faces +22 deg at the
        //    freeze pose (t = 5.90 s). `align_title_card_freeze_heading` must align the freeze
        //    pose to +X (0 deg) rather than rebasing frame 0.
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
                Bone::new("Hips", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
                Bone::new("Head", Some(1), BoneTransform::new(id, [70.0, 0.0, 80.0])),
                Bone::new("RJaw", Some(2), BoneTransform::new(id, [5.0, 10.0, -10.0])),
                Bone::new("LJaw", Some(2), BoneTransform::new(id, [5.0, -10.0, -10.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let frame_count = 301usize;
        let frame_rate = 30.0f32;
        let mut root_keys = Vec::with_capacity(frame_count);
        let mut hips_keys = Vec::with_capacity(frame_count);
        for f in 0..frame_count {
            let t = (f as f32) / frame_rate;
            let yaw_deg = if t < 5.0 { 95.0 } else { 22.0 };
            root_keys.push(BoneTransform::new(
                id,
                [250.0 - (f as f32), -300.0 + (f as f32) * 1.5, 0.0],
            ));
            hips_keys.push(BoneTransform::new(
                rot_z(yaw_deg),
                [0.0, 0.0, if t < 5.0 { 1600.0 } else { 620.0 }],
            ));
        }
        let mut clip = BoundClip {
            name: "Titlecard_SynthBeast".to_string(),
            frame_count,
            frame_rate,
            tracks: vec![Some(root_keys), Some(hips_keys), None, None, None],
        };

        assert!(rebase_root_motion_inner(&mesh, &mut clip, false, false));
        assert!(align_title_card_freeze_heading(
            &mesh,
            &mut clip,
            TITLE_CARD_FREEZE_POSE_REF_SEC,
        ));

        let ref_frame = (f64::from(TITLE_CARD_FREEZE_POSE_REF_SEC) * f64::from(frame_rate)).round() as usize;
        let poses = eval_mesh_bone_poses_at_frame(&mesh, &clip, ref_frame);
        let torso_dx = poses[2].1[0] - poses[1].1[0];
        let torso_dy = poses[2].1[1] - poses[1].1[1];
        let torso_yaw_deg = ow_core::num::atan2_f64(torso_dy, torso_dx).to_degrees();
        assert!(
            torso_yaw_deg.abs() < 1.0 && torso_dx > 50.0,
            "rebased freeze pose must face +X (~0 deg), got yaw={torso_yaw_deg} deg (dx={torso_dx}, dy={torso_dy})"
        );
        // Jaw face normal (+dy, -dx of LJaw->RJaw) must also point +X.
        let lr_x = poses[3].1[0] - poses[4].1[0];
        let lr_y = poses[3].1[1] - poses[4].1[1];
        let face_yaw_deg = ow_core::num::atan2_f64(-lr_x, lr_y).to_degrees();
        assert!(
            face_yaw_deg.abs() < 1.0,
            "rebased freeze pose jaw normal must face +X (~0 deg), got {face_yaw_deg} deg"
        );

        // 2. Fallback root/pelvis rig facing 180 deg backwards at freeze frame must flip to +X.
        let simple_mesh = SkeletalMesh::new(
            vec![
                Bone::new("Bone_ROOT", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("Bone_Pelvis", Some(0), BoneTransform::new(id, [0.0, 0.0, 50.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let mut simple_clip = BoundClip {
            name: "Titlecard_SynthSimple".to_string(),
            frame_count: 10,
            frame_rate: 10.0,
            tracks: vec![
                None,
                Some(vec![BoneTransform::new(rot_z(180.0), [0.0, 0.0, 50.0]); 10]),
            ],
        };
        assert!(align_title_card_freeze_heading(&simple_mesh, &mut simple_clip, 0.5));
        let simple_poses = eval_mesh_bone_poses_at_frame(&simple_mesh, &simple_clip, 5);
        let fwd = quat_rotate_vec_f64(simple_poses[1].0, [1.0, 0.0, 0.0]);
        assert!(
            fwd[0] > 0.99 && fwd[1].abs() < 0.05,
            "180-deg backwards freeze pose must rotate to +X, got fwd={fwd:?}"
        );
    }

    #[test]
    fn glacial_claptrap_roles_and_costar_title_card_match_cleanly() {
        let hints = &["synthetic.anim_ice_bot", "synthetic.anim_bot"];
        assert!(title_card_candidate(
            "synthetic.anim_ice_bot",
            "Titlecard_Titan_Bot",
            hints,
        ));
        assert!(!title_card_candidate(
            "synthetic.anim_ice_bot",
            "Titlecard_Titan",
            hints,
        ));
        assert_eq!(classify_story_anim_role("Titlecard_Knuckledragger_Claptrap"), None);
        assert_eq!(classify_story_anim_role("Typing_Loop"), Some(StoryAnimRole::Typing));
        assert_eq!(classify_story_anim_role("Typing_Frustrated"), Some(StoryAnimRole::Typing));
        assert_eq!(classify_story_anim_role("idle_typing_loop"), Some(StoryAnimRole::Work));
        assert_eq!(classify_story_anim_role("Barge_Door_Enter"), Some(StoryAnimRole::DoorEnter));
        assert_eq!(classify_story_anim_role("Anim_Claptrap_AndOpen"), Some(StoryAnimRole::DoorEnter));
        assert_eq!(classify_story_anim_role("ChargeDoor"), Some(StoryAnimRole::DoorEnter));
        assert_eq!(classify_story_anim_role("Barge_Door_Exit"), Some(StoryAnimRole::DoorEnter));
        assert_eq!(classify_story_anim_role("idle_Blind"), Some(StoryAnimRole::BlindIdle));
        assert_eq!(classify_story_anim_role("idle_Blind_var3"), Some(StoryAnimRole::BlindIdle));
        assert_eq!(classify_story_anim_role("idle_Blind_var2"), Some(StoryAnimRole::BlindIdle));
        assert_eq!(classify_story_anim_role("idle_Blind_var4"), Some(StoryAnimRole::BlindIdle));
        assert_eq!(classify_story_anim_role("idle_Blind_Panic_var1"), Some(StoryAnimRole::BlindIdle));
        assert_eq!(score_story_anim_for_role("idle_Blind_var3", StoryAnimRole::BlindIdle), Some(100));
        assert_eq!(score_story_anim_for_role("idle_Blind_var2", StoryAnimRole::BlindIdle), Some(96));
        assert_eq!(score_story_anim_for_role("idle_Blind_var4", StoryAnimRole::BlindIdle), Some(96));
        assert_eq!(score_story_anim_for_role("idle_Blind_var1", StoryAnimRole::BlindIdle), Some(92));
        assert_eq!(score_story_anim_for_role("idle_Blind", StoryAnimRole::BlindIdle), Some(88));
        assert_eq!(score_story_anim_for_role("idle_Blind_Panic_var1", StoryAnimRole::BlindIdle), Some(80));
        assert_eq!(classify_story_anim_role("Blind_Move_F_var1"), Some(StoryAnimRole::BlindMove));
        let kd_hints = StoryActorArchetype::BossKnuckleDragger.mesh_search_hints().anim_sets;
        let ct_hints = StoryActorArchetype::Claptrap.mesh_search_hints().anim_sets;
        assert_eq!(
            eye_rip_candidate("anim_glacial.anim_knuckledragger", "Titlecard_Knuckledragger", kd_hints),
            Some(StoryAnimRole::EyeRip)
        );
        assert_eq!(
            eye_rip_candidate(
                "anim_glacial.anim_glacial_claptrap",
                "Titlecard_Knuckledragger_Claptrap",
                ct_hints
            ),
            Some(StoryAnimRole::EyeRipVictim)
        );
        assert!(arena_boss_shot_candidate("anim_glacial.anim_knuckledragger", "Shot_1", kd_hints));
        assert!(!arena_boss_shot_candidate("synthetic.anim_titan", "Shot_1", &["synthetic.anim_titan"]));
        for explicit_role in [
            StoryAnimRole::TitleCard,
            StoryAnimRole::Typing,
            StoryAnimRole::DoorEnter,
            StoryAnimRole::BlindIdle,
            StoryAnimRole::BlindMove,
            StoryAnimRole::EyeRip,
            StoryAnimRole::EyeRipVictim,
            StoryAnimRole::HitReact,
        ] {
            assert!(
                !StoryAnimRole::ALL.contains(&explicit_role),
                "explicit role {explicit_role:?} must not enter StoryAnimRole::ALL fallback order"
            );
        }
    }

    #[test]
    fn wb4_hit_react_and_death_collapse_ranking_clamp_and_wave7_invariants() {
        // 1. HitReact clip discovery & priority ranking (explicit role outside StoryAnimRole::ALL).
        assert!(!StoryAnimRole::ALL.contains(&StoryAnimRole::HitReact));
        assert!(StoryAnimRole::HitReact.clamps_at_end());
        assert!(StoryAnimRole::Death.clamps_at_end());
        assert!(!StoryAnimRole::Idle.clamps_at_end());
        assert!(!StoryAnimRole::Move.clamps_at_end());

        for name in [
            "HitReact",
            "Hit_React_F",
            "HardFlinch_Crit_Head",
            "Flinch_Front",
            "Bandit_Flinch_Head",
            "Stagger_Back",
            "Loader_Stagger_Crit",
            "Knockback_Heavy",
            "Pain_Chest",
            "Hurt_Back",
        ] {
            assert_eq!(
                classify_story_anim_role(name),
                Some(StoryAnimRole::HitReact),
                "expected HitReact for {name}"
            );
        }
        assert!(
            score_story_anim_for_role("Hit_React_F", StoryAnimRole::HitReact).unwrap()
                > score_story_anim_for_role("Knockback_Heavy", StoryAnimRole::HitReact).unwrap()
        );
        assert!(
            score_story_anim_for_role("HardFlinch_Crit_Head", StoryAnimRole::HitReact).unwrap()
                > score_story_anim_for_role("Pain_Chest", StoryAnimRole::HitReact).unwrap()
        );
        // Loop, idle, walk, additive, and substring-collision names must NOT match HitReact.
        for rejected in [
            "Flinch_Loop",
            "Stagger_Idle",
            "Idle_Flinch",
            "Walk_Hurt",
            "Run_Stagger",
            "Pain_Loop",
            "ADD_Flinch_Head",
            "Paint_Wall",
            "Melee_Hit_R",
            "Attack_Hit_Front",
            "Death_Stagger",
        ] {
            assert_eq!(
                score_story_anim_for_role(rejected, StoryAnimRole::HitReact),
                None,
                "{rejected} must not match HitReact"
            );
        }

        // 2. Death / collapse discovery & grounded front/back collapse ranking above gib/vaporize.
        for name in [
            "Death_Front",
            "Death_Back",
            "Death_Collapse",
            "Fall_Dead",
            "Collapse_Front",
            "Enemy_Collapse",
            "Bandit_Killed",
            "Die_Back",
            "Dead_Ground",
            "Death_Gib",
            "Death_Vaporize",
            "Explode",
        ] {
            assert_eq!(
                classify_story_anim_role(name),
                Some(StoryAnimRole::Death),
                "expected Death for {name}"
            );
        }
        for grounded in ["Death_Front", "Death_Back", "Death_Collapse", "Fall_Dead"] {
            let g_score = score_story_anim_for_role(grounded, StoryAnimRole::Death).unwrap();
            for gore in ["Death_Gib", "Death_Vaporize", "Explode"] {
                let v_score = score_story_anim_for_role(gore, StoryAnimRole::Death).unwrap();
                assert!(
                    g_score > v_score,
                    "grounded {grounded} ({g_score}) must outrank {gore} ({v_score})"
                );
            }
        }
        // Guard against false token matches on Death.
        for non_death in ["NearDeath_Loop", "Near_Death_Idle", "Skill_Tree", "Soldier_Idle"] {
            assert_eq!(
                score_story_anim_for_role(non_death, StoryAnimRole::Death),
                None,
                "{non_death} must not match Death"
            );
        }

        // 3. Death & HitReact end-frame clamping holds final keyframe rather than wrapping to 0.
        let mk_loaded = |role: StoryAnimRole, name: &str, frames: usize, rate: f32| {
            let seq = AnimSequence {
                name: name.to_string(),
                group: String::new(),
                frame_count: frames,
                frame_rate: rate,
                track_time: frames as f32,
                keys: Vec::new(),
            };
            let bound = BoundClip::new(name, rate, frames, Vec::new());
            LoadedStoryActorClip {
                role,
                name: name.to_string(),
                sequence: seq,
                bound,
                duration_sec: (frames as f32) / rate,
                ak_notifies: Vec::new(),
            }
        };
        // 11 frames at 10 fps -> last keyframe sits at t = 1.0 s.
        let death_clip = mk_loaded(StoryAnimRole::Death, "Death_Front", 11, 10.0);
        assert!((death_clip.playback_time_sec(0.5) - 0.5).abs() < 1e-6);
        assert!((death_clip.playback_time_sec(1.0) - 1.0).abs() < 1e-6);
        assert!(
            (death_clip.playback_time_sec(9.75) - 1.0).abs() < 1e-6,
            "Death clip must clamp at final frame 1.0 s, got {:?}",
            death_clip.playback_time_sec(9.75)
        );
        assert_eq!(death_clip.playback_time_sec(-2.0), 0.0);
        assert_eq!(death_clip.playback_time_sec(f32::NAN), 0.0);

        let hit_clip = mk_loaded(StoryAnimRole::HitReact, "Hit_React_F", 6, 20.0);
        assert!((hit_clip.playback_time_sec(3.0) - 0.25).abs() < 1e-6);

        // Looping Idle wraps cleanly instead of clamping.
        let idle_clip = mk_loaded(StoryAnimRole::Idle, "Idle", 10, 10.0);
        assert!((idle_clip.playback_time_sec(1.25) - 0.25).abs() < 1e-5);

        // 4. LoadedStoryActorAsset helper accessors expose HitReact and Death clips cleanly.
        let mut clips = DetMap::new();
        clips.insert(StoryAnimRole::HitReact, hit_clip);
        clips.insert(StoryAnimRole::Death, death_clip);
        let asset = LoadedStoryActorAsset {
            archetype: StoryActorArchetype::BanditMarauder,
            package_name: "Synth.upk".into(),
            mesh_export: "Synth.Skel".into(),
            mesh: NativeSkeletalMesh::new(
                SkeletalMesh::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                [0.0; 3],
                [1.0; 3],
            ),
            diffuse_rgba: None,
            material_diffuses: Vec::new(),
            material_normals: Vec::new(),
            material_masks: Vec::new(),
            material_creature_colors: Vec::new(),
            clips,
            held_props: Vec::new(),
            bounds_height_uu: 176.0,
            ground_offset_z_uu: 0.0,
        };
        assert_eq!(asset.hit_react_clip().map(|c| c.name.as_str()), Some("Hit_React_F"));
        assert_eq!(asset.death_clip().map(|c| c.name.as_str()), Some("Death_Front"));

        // 5. Wave 7 invariants: IntroDig & calm BlindIdle ranking remain completely preserved.
        assert_eq!(classify_story_anim_role("ClaptrapIntro"), Some(StoryAnimRole::IntroDig));
        assert_eq!(score_story_anim_for_role("ClaptrapIntro", StoryAnimRole::IntroDig), Some(100));
        assert!(
            score_story_anim_for_role("idle_Blind_var3", StoryAnimRole::BlindIdle).unwrap()
                > score_story_anim_for_role("idle_Blind", StoryAnimRole::BlindIdle).unwrap()
        );
    }

    #[test]
    fn sanctuary_cast_archetypes_target_dummy_idle_and_crimson_raider_body_palette_work() {
        let new_sanctuary = [
            StoryActorArchetype::Moxxi,
            StoryActorArchetype::Roland,
            StoryActorArchetype::Lilith,
            StoryActorArchetype::DrZed,
            StoryActorArchetype::Tannis,
            StoryActorArchetype::CrazyEarl,
            StoryActorArchetype::TargetDummy,
            StoryActorArchetype::CitizenMale,
            StoryActorArchetype::CitizenFemale,
            StoryActorArchetype::ResistanceFighter,
        ];
        for arch in new_sanctuary {
            assert!(
                StoryActorArchetype::ALL.contains(&arch),
                "{arch:?} must be listed in StoryActorArchetype::ALL"
            );
            let hints = arch.mesh_search_hints();
            assert!(
                hints
                    .packages
                    .iter()
                    .any(|p| p.to_ascii_lowercase().starts_with("sanctuary")),
                "{arch:?} must include a Sanctuary package hint"
            );
            assert!(!hints.mesh_exports.is_empty());
            assert!(!hints.material_overrides.is_empty());
            assert!(!hints.anim_sets.is_empty());
        }

        // Firing Range TargetDummy struggle idle outscores generic Idle_Patrol while staying below Idle.
        assert_eq!(
            classify_story_anim_role("Shield_Struggle_2"),
            Some(StoryAnimRole::Idle)
        );
        assert!(
            score_story_anim_for_role("Shield_Struggle_2", StoryAnimRole::Idle).unwrap()
                > score_story_anim_for_role("Idle_Patrol", StoryAnimRole::Idle).unwrap()
        );
        assert!(
            score_story_anim_for_role("Idle", StoryAnimRole::Idle).unwrap()
                > score_story_anim_for_role("Shield_Struggle_2", StoryAnimRole::Idle).unwrap()
        );

        // Crimson Raider red/charcoal Master_NPC palette override applies to body slot only and
        // preserves cooked head slot colors cleanly.
        let head_colors = StoryCreatureMaterialColors {
            d_color: [0.75, 0.60, 0.48],
            midtone_a: [0.80, 0.70, 0.60],
            hilight_a: [0.90, 0.80, 0.70],
            shadow_a: [0.40, 0.30, 0.25],
            midtone_b: [0.20, 0.15, 0.10],
            hilight_b: [0.30, 0.25, 0.20],
            shadow_b: [0.05, 0.04, 0.03],
            midtone_c: [0.10, 0.10, 0.10],
            hilight_c: [0.20, 0.20, 0.20],
            shadow_c: [0.05, 0.05, 0.05],
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            emissive_color: None,
            emissive_scale: 1.0,
        };
        let mesh = NativeSkeletalMesh::new(
            SkeletalMesh::new(
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![SkinSection::new(0, 0, 800), SkinSection::new(1, 2400, 2200)],
                vec![
                    "SynthGeneric.Materials.Head01_Mati".into(),
                    "SynthGeneric.Materials.Body_Mati".into(),
                ],
            ),
            Vec::new(),
            vec![
                "SynthGeneric.Materials.Head01_Mati".into(),
                "SynthGeneric.Materials.Body_Mati".into(),
            ],
            Vec::new(),
            [0.0; 3],
            [1.0; 3],
        );
        let mut slot_colors = vec![Some(head_colors.clone()), None];
        apply_resistance_fighter_body_palette(&mesh, &mut slot_colors);
        assert_eq!(slot_colors[0], Some(head_colors), "head slot must stay untouched");
        let body_pal = slot_colors[1]
            .as_ref()
            .expect("ResistanceFighter body slot receives Crimson Raider palette");
        assert_eq!(body_pal, &crimson_raider_resistance_body_palette());
        assert!(
            body_pal.midtone_a[0] > body_pal.midtone_a[1] * 4.0
                && body_pal.midtone_a[0] > body_pal.midtone_a[2] * 4.0,
            "Zone A must be Crimson Raider red: {:?}",
            body_pal.midtone_a
        );
        assert!(
            body_pal.midtone_b[0] < 0.25
                && body_pal.midtone_b[1] < 0.25
                && body_pal.midtone_b[2] < 0.25,
            "Zone B must be dark charcoal: {:?}",
            body_pal.midtone_b
        );

        // Missing directory degrades gracefully to an empty cast map for all Sanctuary archetypes.
        let missing = std::env::temp_dir().join(format!(
            "ow-s2-5-missing-sanctuary-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(load_story_cast_for_map(&missing, "Sanctuary_P", &new_sanctuary).is_empty());
    }

    #[test]
    #[ignore = "requires a local Borderlands 2 installation (OW_BL2_ROOT or Steam default)"]
    fn real_install_loads_full_sanctuary_cast_meshes_textures_and_clips() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let Some(cooked) = install::cooked_folder(&root).ok().flatten() else {
            eprintln!(
                "[S2-5] Skipping real-install check: Borderlands 2 CookedPCConsole not found under {}",
                root.display()
            );
            return;
        };

        let sanctuary_cast = [
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::SirHammerlock,
            StoryActorArchetype::Marcus,
            StoryActorArchetype::Scooter,
            StoryActorArchetype::Moxxi,
            StoryActorArchetype::Roland,
            StoryActorArchetype::Lilith,
            StoryActorArchetype::DrZed,
            StoryActorArchetype::Tannis,
            StoryActorArchetype::CrazyEarl,
            StoryActorArchetype::TargetDummy,
            StoryActorArchetype::CitizenMale,
            StoryActorArchetype::CitizenFemale,
            StoryActorArchetype::ResistanceFighter,
        ];

        let loaded = load_story_cast_for_map(&cooked, "Sanctuary_P", &sanctuary_cast);

        for &arch in &sanctuary_cast {
            let asset = loaded
                .get(&arch)
                .unwrap_or_else(|| panic!("failed to load Sanctuary archetype {arch:?}"));
            let verts = asset.mesh.mesh.vertices.len();
            let tris = asset.mesh.mesh.triangle_count();
            let bones = asset.mesh.mesh.bones.len();
            let tex_desc = match &asset.diffuse_rgba {
                Some((w, h, bytes)) => format!("{w}x{h} ({} bytes)", bytes.len()),
                None => "NONE".to_string(),
            };
            let resolved_slots = asset
                .material_diffuses
                .iter()
                .filter(|d| d.is_some())
                .count();
            let resolved_normals = asset
                .material_normals
                .iter()
                .filter(|n| n.is_some())
                .count();
            let resolved_masks = asset.material_masks.iter().filter(|m| m.is_some()).count();
            let resolved_colors = asset
                .material_creature_colors
                .iter()
                .filter(|c| c.is_some())
                .count();
            let roles: Vec<String> = asset
                .clips
                .iter()
                .map(|(role, clip)| format!("{role:?}:{}({}f)", clip.name, clip.sequence.frame_count))
                .collect();

            eprintln!(
                "[S2-5] {:<26} | pkg={:<22} | mesh={:<44} | verts={:<5} tris={:<5} bones={:<3} | diffuse={:<22} | slots={}/{} nrm={} msk={} col={} | z_min={:<4} h={:<4} | clips={} [{}]",
                arch.display_name(),
                asset.package_name,
                asset.mesh_export,
                verts,
                tris,
                bones,
                tex_desc,
                resolved_slots,
                asset.material_diffuses.len(),
                resolved_normals,
                resolved_masks,
                resolved_colors,
                asset.ground_offset_z_uu as i32,
                asset.bounds_height_uu as i32,
                asset.clips.len(),
                roles.join(", "),
            );

            assert!(verts > 0, "{arch:?} must have decoded vertices");
            assert!(tris > 0, "{arch:?} must have decoded triangles");
            assert!(bones > 0, "{arch:?} must have decoded bones");
            assert!(
                asset.bounds_height_uu > 10.0,
                "{arch:?} bounds_height_uu too small: {}",
                asset.bounds_height_uu
            );
            assert!(
                asset.diffuse_rgba.is_some(),
                "{arch:?} must decode a real diffuse texture"
            );
            assert!(
                asset.clips.contains_key(&StoryAnimRole::Idle),
                "{arch:?} must bind an Idle clip"
            );
            if arch != StoryActorArchetype::CrazyEarl {
                assert!(
                    asset.clips.contains_key(&StoryAnimRole::Move),
                    "{arch:?} must bind a Move clip"
                );
            }
        }

        // Verify ResistanceFighter carries the Crimson Raider red/charcoal body palette + p_Masks.
        let rf = loaded
            .get(&StoryActorArchetype::ResistanceFighter)
            .expect("ResistanceFighter loaded");
        assert!(
            rf.material_masks.iter().any(|m| m.is_some()),
            "ResistanceFighter must decode p_Masks for 3-zone Master_NPC shading"
        );
        assert!(
            rf.material_creature_colors
                .iter()
                .flatten()
                .any(|c| c == &crimson_raider_resistance_body_palette()),
            "ResistanceFighter must carry the Crimson Raider red/charcoal body palette override"
        );

        assert_eq!(loaded.len(), sanctuary_cast.len());
    }

    #[test]
    fn align_root_track_conjugates_tilted_identity_root_via_counter_rotating_child_and_is_idempotent() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let id_neg = [0.0, 0.0, 0.0, -1.0];
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id_neg, [0.0; 3])),
                Bone::new("Hips", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
            ],
            vec![SkinVertex::new(
                [0.0, 0.0, 90.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(1, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );

        // True root tilts 135 deg around X while Hips counter-rotates -135 deg around X so
        // mesh-space Hips stays upright (+Z). Store track 0 in the conjugate convention (`-135`
        // deg X), mirroring cooked `Glacial_Dynamic.upk` `Shot_1`.
        let half = 0.5 * 135.0_f64.to_radians();
        let s = ow_core::num::sin_f64(half) as f32;
        let c = ow_core::num::cos_f64(half) as f32;
        let r0_true = [s, 0.0, 0.0, c];
        let r0_stored_conj = [-s, 0.0, 0.0, c];
        let rc_counter = [-s, 0.0, 0.0, c];

        let mut clip = BoundClip::new(
            "SynthTiltedRoot",
            30.0,
            3,
            vec![
                Some(vec![BoneTransform::new(r0_stored_conj, [0.0; 3]); 3]),
                Some(vec![BoneTransform::new(rc_counter, [0.0, 0.0, 90.0]); 3]),
            ],
        );

        // Before alignment, composed Hips is flipped upside-down (`upZ < 0`).
        let before = eval_mesh_bone_poses_at_frame(&mesh, &clip, 1);
        let up_before = quat_rotate_vec_f64(before[1].0, [0.0, 0.0, 1.0]);
        assert!(up_before[2] < 0.0, "pre-fix Hips upZ must be inverted, got {up_before:?}");

        assert!(
            align_root_track_to_bind_convention(&mesh, &mut clip),
            "tilted conjugated identity-root clip must be conjugated via child uprightness"
        );
        let after = eval_mesh_bone_poses_at_frame(&mesh, &clip, 1);
        let up_after = quat_rotate_vec_f64(after[1].0, [0.0, 0.0, 1.0]);
        assert!(up_after[2] > 0.99, "post-fix Hips upZ must be upright, got {up_after:?}");
        assert_eq!(clip.tracks[0].as_ref().unwrap()[0].rotation, r0_true);

        // Strictly idempotent on re-run.
        assert!(
            !align_root_track_to_bind_convention(&mesh, &mut clip),
            "already-upright identity-root clip must not be conjugated a second time"
        );
    }

    #[test]
    fn rebase_root_motion_absorbs_inverted_root_into_child_keeping_boss_upright_and_grounded() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("Hips", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
                Bone::new("Head", Some(1), BoneTransform::new(id, [10.0, 0.0, 110.0])),
                Bone::new("LFoot", Some(1), BoneTransform::new(id, [0.0, 0.0, -90.0])),
            ],
            vec![SkinVertex::new(
                [0.0, 0.0, 0.0],
                [0.0, 0.0],
                0,
                vec![Influence::new(3, 1.0)],
            )],
            vec![0, 0, 0],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );

        // Root is flipped 180 deg around X at z = +1980 while Hips counter-rotates 180 deg
        // around X at local z = +380 so composed Hips sits upright at world z = +1600.
        let flip_x = [1.0, 0.0, 0.0, 0.0];
        let mut clip = BoundClip::new(
            "SynthShot1",
            30.0,
            2,
            vec![
                Some(vec![
                    BoneTransform::new(flip_x, [400.0, -200.0, 1980.0]),
                    BoneTransform::new(flip_x, [350.0, -180.0, 1980.0]),
                ]),
                Some(vec![
                    BoneTransform::new(flip_x, [0.0, 0.0, 380.0]),
                    BoneTransform::new(flip_x, [0.0, 0.0, 380.0]),
                ]),
                None,
                None,
            ],
        );

        assert!(rebase_root_motion_inner(&mesh, &mut clip, false, false));
        let poses = eval_mesh_bone_poses_at_frame(&mesh, &clip, 1);
        let root_up = quat_rotate_vec_f64(poses[0].0, [0.0, 0.0, 1.0]);
        let hips_up = quat_rotate_vec_f64(poses[1].0, [0.0, 0.0, 1.0]);
        assert!(root_up[2] > 0.99, "absorbed Root must be upright, got {root_up:?}");
        assert!(hips_up[2] > 0.99, "rebased Hips must remain upright, got {hips_up:?}");
        assert!(
            poses[2].1[2] > poses[1].1[2] && poses[1].1[2] > poses[3].1[2],
            "Head > Hips > Foot Z ordering required, got head={:?} hips={:?} foot={:?}",
            poses[2].1[2],
            poses[1].1[2],
            poses[3].1[2]
        );
        assert!(
            poses[3].1[2].abs() < 1e-3 && poses[1].1[0].abs() < 1e-3 && poses[1].1[1].abs() < 1e-3,
            "boss must stay grounded at foot z ~ 0 and centered in XY, got hips={:?} foot={:?}",
            poses[1].1,
            poses[3].1
        );
    }

    #[test]
    fn align_title_card_freeze_heading_prefers_jaw_over_backward_leaning_torso() {
        use crate::skeletal::{Bone, BoneTransform};

        let id = [0.0, 0.0, 0.0, 1.0];
        let half = 0.5 * 20.0_f64.to_radians();
        let yaw_20 = [0.0, 0.0, ow_core::num::sin_f64(half) as f32, ow_core::num::cos_f64(half) as f32];
        // Rearing boss: Head leans behind Hips (`x = -25`) while RJaw/LJaw face forward (+20 deg).
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("Hips", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
                Bone::new("Head", Some(1), BoneTransform::new(id, [-25.0, 0.0, 110.0])),
                Bone::new("RJaw", Some(2), BoneTransform::new(id, [10.0, 12.0, -5.0])),
                Bone::new("LJaw", Some(2), BoneTransform::new(id, [10.0, -12.0, -5.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let mut clip = BoundClip::new(
            "SynthRearingTitleCard",
            30.0,
            2,
            vec![
                Some(vec![BoneTransform::new(id, [0.0; 3]); 2]),
                Some(vec![BoneTransform::new(yaw_20, [0.0, 0.0, 90.0]); 2]),
                None,
                None,
                None,
            ],
        );

        assert!(align_title_card_freeze_heading(&mesh, &mut clip, 0.0));
        let poses = eval_mesh_bone_poses_at_frame(&mesh, &clip, 0);
        let lr_x = poses[3].1[0] - poses[4].1[0];
        let lr_y = poses[3].1[1] - poses[4].1[1];
        let face_yaw_deg = ow_core::num::atan2_f64(-lr_x, lr_y).to_degrees();
        assert!(
            face_yaw_deg.abs() < 1.0,
            "rearing boss jaw normal must face +X (~0 deg), not flip 180 deg; got {face_yaw_deg:?}"
        );
    }

    #[test]
    fn refine_ground_offset_lifts_hanging_bind_appendages_without_shifting_grounded_meshes() {
        use crate::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let id = [0.0, 0.0, 0.0, 1.0];
        // Synthetic beast whose bind-pose finger hangs at z = -34 while feet sit at z = 0;
        // Idle lifts the finger to z = -12 so lowest animated contact is -12 (not -34).
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("Finger", Some(0), BoneTransform::new(id, [0.0, 0.0, -34.0])),
                Bone::new("Foot", Some(0), BoneTransform::new(id, [0.0, 0.0, 0.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, -34.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 1, vec![Influence::new(2, 1.0)]),
                SkinVertex::new([0.0, 0.0, 200.0], [0.0, 0.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let (bind_min, height) = compute_mesh_vertical_bounds(&mesh, 0.0, 0.0);
        assert!((bind_min - (-34.0)).abs() < 1e-4);

        let idle_bound = BoundClip::new(
            "Idle_var1",
            30.0,
            3,
            vec![
                None,
                Some(vec![BoneTransform::new(id, [0.0, 0.0, -12.0]); 3]),
                None,
            ],
        );
        let mut clips = DetMap::new();
        clips.insert(
            StoryAnimRole::Idle,
            LoadedStoryActorClip {
                role: StoryAnimRole::Idle,
                name: "Idle_var1".to_string(),
                sequence: AnimSequence {
                    name: "Idle_var1".to_string(),
                    group: String::new(),
                    frame_rate: 30.0,
                    frame_count: 3,
                    track_time: 3.0,
                    keys: Vec::new(),
                },
                bound: idle_bound,
                duration_sec: 0.1,
                ak_notifies: Vec::new(),
            },
        );
        let refined = refine_ground_offset_from_idle_clip(&mesh, &clips, bind_min, height);
        assert!(
            (refined - (-12.0)).abs() < 1e-3,
            "hanging bind appendage (-34) must refine to grounded Idle min (-12), got {refined:?}"
        );

        // Already-grounded Idle (within 6 uu of bind min) stays unchanged.
        let flat_bound = BoundClip::new(
            "Idle_Flat",
            30.0,
            2,
            vec![
                None,
                Some(vec![BoneTransform::new(id, [0.0, 0.0, -31.0]); 2]),
                None,
            ],
        );
        clips.insert(
            StoryAnimRole::Idle,
            LoadedStoryActorClip {
                role: StoryAnimRole::Idle,
                name: "Idle_Flat".to_string(),
                sequence: AnimSequence {
                    name: "Idle_Flat".to_string(),
                    group: String::new(),
                    frame_rate: 30.0,
                    frame_count: 2,
                    track_time: 2.0,
                    keys: Vec::new(),
                },
                bound: flat_bound,
                duration_sec: 0.1,
                ak_notifies: Vec::new(),
            },
        );
        let unchanged = refine_ground_offset_from_idle_clip(&mesh, &clips, bind_min, height);
        assert!((unchanged - bind_min).abs() < 1e-5);
    }

    #[test]
    fn blind_idle_and_idle_strictly_reject_dance_and_celebratory_clips() {
        for forbidden in [
            "Dance_1",
            "idle_dance_var1",
            "idle_dance_var2",
            "idle_dance_var3",
            "antic_dance_var2",
            "idle_Blind_Dance",
            "Doing_Donut",
            "Flip_Bird",
        ] {
            assert_eq!(
                score_story_anim_for_role(forbidden, StoryAnimRole::BlindIdle),
                None,
                "{forbidden} must never score for BlindIdle"
            );
            assert_eq!(
                score_story_anim_for_role(forbidden, StoryAnimRole::Idle),
                None,
                "{forbidden} must never score for Idle"
            );
        }
    }

    #[test]
    #[ignore = "requires local BL2 install; verifies KD Shot_1 upright boss-intro pose, combat grounding, and Claptrap BlindIdle/IntroDig"]
    fn real_install_kd_shot1_boss_intro_and_claptrap_poses_are_upright_and_grounded() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = install::cooked_folder(&root)
            .ok()
            .flatten()
            .expect("BL2 CookedPCConsole required");

        let cast = load_story_cast_for_map(
            &cooked,
            "Glacial_P",
            &[
                StoryActorArchetype::BossKnuckleDragger,
                StoryActorArchetype::Claptrap,
            ],
        );

        // 1. Knuckle Dragger: verify Shot_1 TitleCard uprightness across 5.70..6.10 s AND hold frame 6.10 s,
        //    plus combat Idle / Move / Attack bone Z & refined grounding.
        let kd = cast
            .get(&StoryActorArchetype::BossKnuckleDragger)
            .expect("BossKnuckleDragger must load from Glacial_P");
        let mesh = &kd.mesh.mesh;
        let bind_clip = BoundClip::new("Bind", 30.0, 1, vec![None; mesh.bones.len()]);
        let bind_w = eval_mesh_bone_poses_at_frame(mesh, &bind_clip, 0);
        let find_b = |name: &str| -> usize {
            mesh.bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(name))
                .unwrap_or_else(|| panic!("missing KD bone {name}"))
        };
        let b_hips = find_b("Hips");
        let b_spine2 = find_b("Spine2");
        let b_head = find_b("Head");
        let b_lfoot = find_b("LFoot");
        let b_rfoot = find_b("RFoot");
        let b_ltoe = find_b("LToe");
        let b_rtoe = find_b("RToe");
        let b_ljaw = find_b("LJaw");
        let b_rjaw = find_b("RJaw");
        let hips_local_up = quat_rotate_vec_f64(quat_conj_f64(bind_w[b_hips].0), [0.0, 0.0, 1.0]);
        let spine2_local_up = quat_rotate_vec_f64(quat_conj_f64(bind_w[b_spine2].0), [0.0, 0.0, 1.0]);

        let title = kd
            .clips
            .get(&StoryAnimRole::TitleCard)
            .expect("KD must bind Shot_1 TitleCard");
        assert!(
            title.name.eq_ignore_ascii_case("Shot_1"),
            "KD TitleCard must bind Shot_1, got {:?}",
            title.name
        );
        assert!(
            kd.ground_offset_z_uu > -20.0 && kd.ground_offset_z_uu < 0.0,
            "KD ground_offset_z_uu must refine past hanging -34.26 bind fingertips, got {:?}",
            kd.ground_offset_z_uu
        );

        let r1 = |v: f64| -> i32 { ow_core::num::round_half_even(v * 10.0) as i32 };
        let r2 = |v: f64| -> i32 { ow_core::num::round_half_even(v * 100.0) as i32 };

        // Full 5.70..6.10 s boss-intro window (frames 171..=183 at 30 fps):
        // KD must NEVER be upside-down: Head.z > Spine2.z > Hips.z and positive torso upZ on every frame!
        for frame in 171usize..=183usize {
            let w = eval_mesh_bone_poses_at_frame(mesh, &title.bound, frame);
            let head_z = w[b_head].1[2];
            let spine_z = w[b_spine2].1[2];
            let hips_z = w[b_hips].1[2];
            let foot_z = w[b_lfoot].1[2].min(w[b_rfoot].1[2]);
            let toe_z = w[b_ltoe].1[2].min(w[b_rtoe].1[2]);
            let hips_up_z = quat_rotate_vec_f64(w[b_hips].0, hips_local_up)[2];
            let spine_up_z = quat_rotate_vec_f64(w[b_spine2].0, spine2_local_up)[2];
            let lr_x = w[b_rjaw].1[0] - w[b_ljaw].1[0];
            let lr_y = w[b_rjaw].1[1] - w[b_ljaw].1[1];
            let jaw_yaw_deg = ow_core::num::atan2_f64(-lr_x, lr_y).to_degrees();
            eprintln!(
                "[KD Shot_1] f={frame} headZ*10={} spineZ*10={} hipsZ*10={} footZ*10={} toeZ*10={} hipsUpZ*100={} spineUpZ*100={} jawYawDeg*10={}",
                r1(head_z),
                r1(spine_z),
                r1(hips_z),
                r1(foot_z),
                r1(toe_z),
                r2(hips_up_z),
                r2(spine_up_z),
                r1(jaw_yaw_deg),
            );
            assert!(
                head_z > spine_z && spine_z > hips_z && hips_z > 50.0,
                "KD Shot_1 f={frame} must stay upright (head > spine > hips > 50), got head={head_z:?} spine={spine_z:?} hips={hips_z:?}"
            );
            assert!(
                spine_up_z > 0.4 && hips_up_z > 0.0,
                "KD Shot_1 f={frame} must have non-inverted torso/hips up-vector, got spine_up_z={spine_up_z:?} hips_up_z={hips_up_z:?}"
            );
        }

        // Boss title-card hold frame (t = 6.10 s, frame 183): standing upright on both feet,
        // roaring directly toward +X (~0 deg jaw yaw), Head > Spine2 > Hips > Feet ~ 0..20 uu!
        let hold_f = (f64::from(TITLE_CARD_FREEZE_POSE_REF_SEC) * f64::from(title.bound.frame_rate))
            .round() as usize;
        let hold_w = eval_mesh_bone_poses_at_frame(mesh, &title.bound, hold_f);
        let hold_head_z = hold_w[b_head].1[2];
        let hold_hips_z = hold_w[b_hips].1[2];
        let hold_foot_z = hold_w[b_lfoot].1[2].min(hold_w[b_rfoot].1[2]);
        let hold_toe_z = hold_w[b_ltoe].1[2].min(hold_w[b_rtoe].1[2]);
        let hold_hips_up_z = quat_rotate_vec_f64(hold_w[b_hips].0, hips_local_up)[2];
        let hold_spine_up_z = quat_rotate_vec_f64(hold_w[b_spine2].0, spine2_local_up)[2];
        let hold_lr_x = hold_w[b_rjaw].1[0] - hold_w[b_ljaw].1[0];
        let hold_lr_y = hold_w[b_rjaw].1[1] - hold_w[b_ljaw].1[1];
        let hold_jaw_yaw_deg = ow_core::num::atan2_f64(-hold_lr_x, hold_lr_y).to_degrees();
        assert!(
            hold_head_z > hold_hips_z && hold_hips_z > hold_foot_z && hold_foot_z > hold_toe_z,
            "KD hold frame f={hold_f} must order Head > Hips > Foot > Toe: head={hold_head_z:?} hips={hold_hips_z:?} foot={hold_foot_z:?} toe={hold_toe_z:?}"
        );
        assert!(
            hold_toe_z > -15.0 && hold_toe_z < 20.0,
            "KD hold frame toes must plant near ground plane, got toe_z={hold_toe_z:?}"
        );
        assert!(
            hold_hips_up_z > 0.90 && hold_spine_up_z > 0.90,
            "KD hold frame must stand tall upright, got hips_up_z={hold_hips_up_z:?} spine_up_z={hold_spine_up_z:?}"
        );
        assert!(
            hold_jaw_yaw_deg.abs() < 3.0,
            "KD hold frame must face +X (~0 deg), got jaw_yaw_deg={hold_jaw_yaw_deg:?}"
        );

        // Combat Idle: Head > Hips > Feet and positive spine up-vector across all sampled frames.
        let idle = kd
            .clips
            .get(&StoryAnimRole::Idle)
            .expect("KD must bind Idle clip");
        for step in 0..=4 {
            let f = (idle.bound.frame_count.saturating_sub(1) * step) / 4;
            let w = eval_mesh_bone_poses_at_frame(mesh, &idle.bound, f);
            let hz = w[b_head].1[2];
            let pz = w[b_hips].1[2];
            let fz = w[b_lfoot].1[2].min(w[b_rfoot].1[2]);
            let sp_up_z = quat_rotate_vec_f64(w[b_spine2].0, spine2_local_up)[2];
            eprintln!(
                "[KD Idle] f={f} headZ*10={} hipsZ*10={} footZ*10={} spineUpZ*100={} groundOffset*10={}",
                r1(hz),
                r1(pz),
                r1(fz),
                r2(sp_up_z),
                r1(f64::from(kd.ground_offset_z_uu)),
            );
            assert!(
                hz > pz && pz > fz && fz > -5.0 && fz < 30.0,
                "KD Idle f={f} must keep Head > Hips > Feet grounded: head={hz:?} hips={pz:?} foot={fz:?}"
            );
            assert!(
                sp_up_z > 0.25,
                "KD Idle f={f} must have positive torso upZ, got {sp_up_z:?}"
            );
        }

        // 2. Claptrap: calm BlindIdle (NEVER dance!), grounded IntroDig with bounded XY sway.
        let ct = cast
            .get(&StoryActorArchetype::Claptrap)
            .expect("Claptrap must load from Glacial_P");
        let ct_mesh = &ct.mesh.mesh;
        let b_body = ct_mesh
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("Bone_Body"))
            .expect("Claptrap Bone_Body");
        let b_whl = ct_mesh
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("Bone_Wheel_Roll"))
            .expect("Claptrap Bone_Wheel_Roll");
        let b_ant = ct_mesh
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("Bone_AntennaC"))
            .expect("Claptrap Bone_AntennaC");

        let blind = ct
            .clips
            .get(&StoryAnimRole::BlindIdle)
            .expect("Claptrap must bind BlindIdle");
        assert!(
            !blind.name.to_ascii_lowercase().contains("dance"),
            "Claptrap BlindIdle must never pick a dance clip, got {:?}",
            blind.name
        );
        assert!(
            blind.name.eq_ignore_ascii_case("idle_Blind_var3"),
            "Claptrap BlindIdle must select calm idle_Blind_var3, got {:?}",
            blind.name
        );
        for step in 0..=4 {
            let f = (blind.bound.frame_count.saturating_sub(1) * step) / 4;
            let w = eval_mesh_bone_poses_at_frame(ct_mesh, &blind.bound, f);
            assert!(
                w[b_ant].1[2] > w[b_body].1[2] && w[b_body].1[2] > w[b_whl].1[2] && w[b_whl].1[2] > 10.0,
                "Claptrap BlindIdle f={f} must stay upright on wheel: ant={:?} body={:?} wheel={:?}",
                w[b_ant].1[2],
                w[b_body].1[2],
                w[b_whl].1[2]
            );
        }

        let intro = ct
            .clips
            .get(&StoryAnimRole::IntroDig)
            .expect("Claptrap must bind IntroDig");
        let mut max_xy_drift = 0.0f64;
        for step in 0..=10 {
            let f = (intro.bound.frame_count.saturating_sub(1) * step) / 10;
            let w = eval_mesh_bone_poses_at_frame(ct_mesh, &intro.bound, f);
            let d = ow_core::num::sqrt_f64(w[b_body].1[0] * w[b_body].1[0] + w[b_body].1[1] * w[b_body].1[1]);
            max_xy_drift = max_xy_drift.max(d);
            assert!(
                w[b_ant].1[2] > w[b_body].1[2] && w[b_body].1[2] > w[b_whl].1[2] && w[b_whl].1[2] > 10.0,
                "Claptrap IntroDig f={f} must stay upright on wheel: ant={:?} body={:?} wheel={:?}",
                w[b_ant].1[2],
                w[b_body].1[2],
                w[b_whl].1[2]
            );
        }
        eprintln!(
            "[Claptrap] BlindIdle={:?} IntroDig={:?} maxIntroDigXY*10={} groundOffset*10={}",
            blind.name,
            intro.name,
            r1(max_xy_drift),
            r1(f64::from(ct.ground_offset_z_uu)),
        );
        assert!(
            max_xy_drift < 45.0,
            "Claptrap IntroDig must stay anchored without drifting out of frame, got max_xy={max_xy_drift:?}"
        );
    }

    #[test]
    fn static_mesh_lod0_to_rigid_skeletal_mesh_converts_and_enforces_bounds() {
        use crate::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};

        let mut asset = MeshAsset::default();
        asset.path = "SynthProp.Meshes.Tool".to_string();
        let mut lod = MeshLod::default();
        for p in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]] {
            let mut v = MeshVertex::default();
            v.position = p;
            v.uvs = vec![[0.25, 0.75]];
            lod.vertices.push(v);
        }
        lod.indices = vec![0, 1, 2];
        let mut sec = MeshSection::default();
        sec.material_path = "SynthProp.Materials.Mat_Tool".to_string();
        sec.first_index = 0;
        sec.face_count = 1;
        lod.sections = vec![sec];
        asset.lods = vec![lod];

        let (skel, mats) = static_mesh_lod0_to_rigid_skeletal_mesh(&asset)
            .expect("valid synthetic StaticMesh LOD0 must convert cleanly");
        assert_eq!(skel.bones.len(), 1);
        assert_eq!(skel.vertices.len(), 3);
        assert_eq!(skel.indices, vec![0, 1, 2]);
        assert_eq!(skel.sections.len(), 1);
        assert_eq!(skel.materials, vec!["Mat_Tool".to_string()]);
        assert_eq!(mats, vec!["SynthProp.Materials.Mat_Tool".to_string()]);

        // Out-of-range index must be rejected strictly (Rule 5).
        let mut bad_idx = asset.clone();
        bad_idx.lods[0].indices[2] = 99;
        assert!(static_mesh_lod0_to_rigid_skeletal_mesh(&bad_idx).is_none());

        // Non-finite position must be rejected strictly.
        let mut bad_pos = asset;
        bad_pos.lods[0].vertices[0].position[1] = f32::NAN;
        assert!(static_mesh_lod0_to_rigid_skeletal_mesh(&bad_pos).is_none());
    }

    #[test]
    #[ignore = "requires local BL2 install; verifies dynamic Shovel, EchoDevice, ClaptrapEye prop extraction and Claptrap Act1->Act2 yaw alignment"]
    fn real_install_extracts_claptrap_shovel_echo_and_kd_eye_props_and_verifies_intro_alignment() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let Some(cooked) = install::cooked_folder(&root).ok().flatten() else {
            eprintln!("skipping: local BL2 CookedPCConsole not found");
            return;
        };
        let cast = load_story_cast_for_map(
            &cooked,
            "Glacial_P",
            &[
                StoryActorArchetype::Claptrap,
                StoryActorArchetype::BossKnuckleDragger,
            ],
        );

        let ct = cast
            .get(&StoryActorArchetype::Claptrap)
            .expect("Claptrap must load from Glacial_P");
        let shovel = ct
            .held_prop(StoryHeldPropKind::Shovel)
            .expect("Claptrap must dynamically extract Shovel prop");
        assert!(
            shovel.mesh_export.to_ascii_lowercase().contains("shovel"),
            "unexpected Shovel mesh export: {:?}",
            shovel.mesh_export
        );
        assert_eq!(shovel.bone_name, "Bone_FingerR_A");
        assert!(shovel.mesh.vertices.len() > 20 && shovel.mesh.indices.len() >= 30);
        assert!(
            shovel.material_diffuses.iter().any(Option::is_some),
            "Shovel must decode a diffuse texture"
        );
        eprintln!(
            "[W6-10 PROP] Shovel: export={:?} bone={}({}) verts={} tris={} compT={:?} compR={:?} compS={:?} dif={}",
            shovel.mesh_export,
            shovel.bone_name,
            shovel.bone_index,
            shovel.mesh.vertices.len(),
            shovel.mesh.indices.len() / 3,
            shovel.component_translation,
            shovel.component_rotation_ru,
            shovel.component_scale,
            shovel.material_diffuses.iter().filter(|d| d.is_some()).count(),
        );

        let echo = ct
            .held_prop(StoryHeldPropKind::EchoDevice)
            .expect("Claptrap must dynamically extract EchoDevice prop");
        assert!(
            echo.mesh_export.to_ascii_lowercase().contains("echo"),
            "unexpected EchoDevice mesh export: {:?}",
            echo.mesh_export
        );
        assert_eq!(echo.socket_name.as_deref(), Some("RightHand"));
        assert_eq!(echo.bone_name, "Bone_FingerR_A");
        assert!(echo.mesh.vertices.len() > 20 && echo.mesh.indices.len() >= 30);
        assert!(
            echo.material_diffuses.iter().any(Option::is_some),
            "EchoDevice must decode a diffuse texture"
        );
        eprintln!(
            "[W6-10 PROP] EchoDevice: export={:?} socket={:?} bone={}({}) verts={} tris={} sockT={:?} sockR={:?} compT={:?} compR={:?} compS={:?} dif={}",
            echo.mesh_export,
            echo.socket_name,
            echo.bone_name,
            echo.bone_index,
            echo.mesh.vertices.len(),
            echo.mesh.indices.len() / 3,
            echo.socket_location,
            echo.socket_rotation_ru,
            echo.component_translation,
            echo.component_rotation_ru,
            echo.component_scale,
            echo.material_diffuses.iter().filter(|d| d.is_some()).count(),
        );

        // Verify Knuckle Dragger extracts ClapTrapEye dynamically on lFinger43 (`ORACLE-LIVE-2`
        // `eye_rip_truth.json` `InterpActor_20`: `BaseBoneName = lFinger43`, `RelLoc`, `RelRot`).
        let kd = cast
            .get(&StoryActorArchetype::BossKnuckleDragger)
            .expect("Knuckle Dragger must load from Glacial_P");
        let eye = kd
            .held_prop(StoryHeldPropKind::ClaptrapEye)
            .expect("Knuckle Dragger must dynamically extract ClaptrapEye prop");
        assert!(
            eye.mesh_export.to_ascii_lowercase().contains("claptrapeye"),
            "unexpected ClaptrapEye export: {:?}",
            eye.mesh_export
        );
        assert!(
            eye.bone_name.eq_ignore_ascii_case("lFinger43"),
            "expected lFinger43, got {:?}",
            eye.bone_name
        );
        assert!(
            (eye.socket_location[0] - 17.7949).abs() < 0.05,
            "expected live lFinger43 RelativeLocation.X ~= 17.7949, got {:?}",
            eye.socket_location
        );
        assert!(eye.mesh.vertices.len() > 12 && eye.mesh.indices.len() >= 18);
        eprintln!(
            "[W6-10 PROP] ClaptrapEye: export={:?} socket={:?} bone={}({}) verts={} tris={} sockT={:?} sockR={:?} sockS={:?} compS={:?} dif={}",
            eye.mesh_export,
            eye.socket_name,
            eye.bone_name,
            eye.bone_index,
            eye.mesh.vertices.len(),
            eye.mesh.indices.len() / 3,
            eye.socket_location,
            eye.socket_rotation_ru,
            eye.socket_scale,
            eye.component_scale,
            eye.material_diffuses.iter().filter(|d| d.is_some()).count(),
        );

        // Diagnostic check of Claptrap IntroDig (Act 1) -> IntroSpeech (Act 2) alignment.
        let ct_mesh = &ct.mesh.mesh;
        let b_body = ct_mesh
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("Bone_Body"))
            .expect("Bone_Body");
        let bind_w = eval_mesh_bone_poses_at_frame(
            ct_mesh,
            &ct.clips.get(&StoryAnimRole::Idle).expect("Idle").bound,
            0,
        );
        let idle_fwd = quat_rotate_vec_f64(bind_w[b_body].0, [0.0, 0.0, 1.0]);
        let idle_yaw = ow_core::num::atan2_f64(idle_fwd[1], idle_fwd[0]).to_degrees();
        let intro_dig = ct.clips.get(&StoryAnimRole::IntroDig).expect("IntroDig");
        let intro_speech = ct
            .clips
            .get(&StoryAnimRole::IntroSpeech)
            .expect("IntroSpeech");
        let yaw_at = |clip: &BoundClip, f: usize| -> f64 {
            let w = eval_mesh_bone_poses_at_frame(ct_mesh, clip, f);
            // Measure horizontal forward direction via Bone_WheelFulcrum or Bone_Body local axis
            let q = w[b_body].0;
            // Compute local axis pointing along +X in bind pose
            let bind_b = ct_mesh.bones[b_body].bind;
            let _ = bind_b;
            let q_idle_inv = quat_conj_f64(bind_w[b_body].0);
            let q_rel = quat_mul_f64(q, q_idle_inv);
            let fwd = quat_rotate_vec_f64(q_rel, [1.0, 0.0, 0.0]);
            ow_core::num::atan2_f64(fwd[1], fwd[0]).to_degrees()
        };
        let dig_f0 = yaw_at(&intro_dig.bound, 0);
        let dig_mid = yaw_at(&intro_dig.bound, intro_dig.bound.frame_count / 2);
        let dig_end = yaw_at(
            &intro_dig.bound,
            intro_dig.bound.frame_count.saturating_sub(1),
        );
        let sp_f0 = yaw_at(&intro_speech.bound, 0);
        let sp_mid = yaw_at(&intro_speech.bound, intro_speech.bound.frame_count / 2);
        let sp_end = yaw_at(
            &intro_speech.bound,
            intro_speech.bound.frame_count.saturating_sub(1),
        );
        eprintln!(
            "[W6-10 ALIGN] idle_ref={idle_yaw:?}deg | IntroDig(f0={dig_f0:?}, mid={dig_mid:?}, end={dig_end:?}) | IntroSpeech(f0={sp_f0:?}, mid={sp_mid:?}, end={sp_end:?})"
        );
        // Act 1 end heading must match Act 2 start heading smoothly (within 25 deg)!
        let mut diff = (dig_end - sp_f0) % 360.0;
        if diff > 180.0 {
            diff -= 360.0;
        }
        if diff < -180.0 {
            diff += 360.0;
        }
        assert!(
            diff.abs() < 25.0,
            "Act 1 IntroDig end yaw ({dig_end:?} deg) must align smoothly with Act 2 IntroSpeech start yaw ({sp_f0:?} deg), delta={diff:?} deg"
        );
    }
}
