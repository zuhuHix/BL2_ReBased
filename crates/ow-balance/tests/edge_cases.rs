//! Edge-case tests for `ow-balance` vocabulary types and level-cap rules.
//!
//! Synthetic fixtures only. AI-assisted (Antigravity / swarm worker w27-ow-ai-attr-bal).

use ow_balance::cap::{BASE_LEVEL_CAP, item_stage_cap, max_exp_level};
use ow_balance::types::{
    BalanceError, GameStage, LevelCapPack, LevelCapUpgrades, OpLevel, Playthrough,
};

#[test]
fn playthrough_and_op_level_bounds() {
    assert!(Playthrough::from_index(-1).is_err());
    assert!(Playthrough::from_index(3).is_err());
    assert_eq!(Playthrough::from_index(0).unwrap(), Playthrough::NORMAL);
    assert_eq!(Playthrough::from_index(2).unwrap(), Playthrough::UVHM);

    assert!(Playthrough::from_count(0).is_err());
    assert!(Playthrough::from_count(4).is_err());
    assert_eq!(Playthrough::from_count(1).unwrap().index(), 0);
    assert_eq!(Playthrough::from_count(3).unwrap().index(), 2);

    assert!(OpLevel::new(11).is_err());
    let op5 = OpLevel::new(5).unwrap();
    assert!(matches!(
        op5.check_playthrough(Playthrough::NORMAL),
        Err(BalanceError::OpLevelOutsideUvhm { op: 5, .. })
    ));
    assert!(matches!(
        op5.check_playthrough(Playthrough::TVHM),
        Err(BalanceError::OpLevelOutsideUvhm { op: 5, .. })
    ));
    assert!(op5.check_playthrough(Playthrough::UVHM).is_ok());
    let op0 = OpLevel::new(0).unwrap();
    assert!(op0.check_playthrough(Playthrough::NORMAL).is_ok());
}

#[test]
fn level_cap_upgrades_and_item_stage_cap_partial_packs() {
    assert!(matches!(
        LevelCapUpgrades::from_bits(0x8),
        Err(BalanceError::UnknownLevelCapPackBits { bits: 0x8 })
    ));

    let op10 = OpLevel::new(10).unwrap();
    let partial_cases: &[(u32, i32)] = &[
        (0x0, BASE_LEVEL_CAP), // 50
        (0x4, 58),             // Third only
        (0x1, 61),             // First only
        (0x2, 61),             // Second only
        (0x5, 69),             // First + Third
        (0x3, 72),             // First + Second
    ];
    for &(bits, expected) in partial_cases {
        let upgrades = LevelCapUpgrades::from_bits(bits).unwrap();
        assert_eq!(max_exp_level(upgrades).get(), expected);
        assert_eq!(
            item_stage_cap(Playthrough::UVHM, op10, upgrades).unwrap(),
            GameStage(expected),
            "partial pack bits {bits:#x} must not add OP bonus"
        );
    }

    let all = LevelCapUpgrades::ALL;
    assert_eq!(max_exp_level(all).get(), 80);
    assert_eq!(
        item_stage_cap(Playthrough::UVHM, op10, all).unwrap(),
        GameStage(90)
    );
    let op0 = OpLevel::new(0).unwrap();
    assert_eq!(
        item_stage_cap(Playthrough::NORMAL, op0, all).unwrap(),
        GameStage(BASE_LEVEL_CAP)
    );
    assert_eq!(
        item_stage_cap(Playthrough::TVHM, op0, all).unwrap(),
        GameStage(BASE_LEVEL_CAP)
    );
    let _ = LevelCapPack::First;
}
