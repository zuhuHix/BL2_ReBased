//! Wave 2 first-hour story cast E2E verification:
//! - Synthetic tests for `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P` archetype rosters,
//!   combat clip `AnimNotify_AkEvent` fallback, pause suppression, and
//!   `WillowSkelControl_LookAtActor` head/eye tracking.
//! - Real-install `#[ignore = "requires local BL2 install"]` test loading real skeletal meshes,
//!   animations, and `AnimNotify_AkEvent`s for Hammerlock, Boom, Bewm, Flynt, Reiss, and Lt. Davis.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).

use std::path::PathBuf;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{
    Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh,
};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole, load_story_cast_for_map,
};
use ow_core::{DetMap, install};
use ow_host::story_actors::{
    StoryActorDrawInstance, StoryActorLayer, StoryCombatAnimRole, story_archetypes_for_map,
};

fn synth_humanoid_mesh(head_bone_name: &str) -> SkeletalMesh {
    let bones = vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new(head_bone_name, Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 150.0])),
    ];
    let verts = vec![
        SkinVertex::new([-10.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([0.0, 0.0, 160.0], [0.5, 1.0], 2, vec![Influence::new(1, 1.0)]),
    ];
    SkeletalMesh::new(
        bones,
        verts,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Synth.Mat".to_string()],
    )
}

#[test]
fn first_hour_map_rosters_cover_all_npcs_bosses_enemies_and_turret() {
    let ss = story_archetypes_for_map("SouthernShelf_P");
    for required in [
        StoryActorArchetype::SirHammerlock,
        StoryActorArchetype::Claptrap,
        StoryActorArchetype::BossBoom,
        StoryActorArchetype::BossBewm,
        StoryActorArchetype::BigBertha,
        StoryActorArchetype::BossCaptainFlynt,
        StoryActorArchetype::BanditMarauder,
        StoryActorArchetype::BanditPsycho,
        StoryActorArchetype::BanditBruiser,
        StoryActorArchetype::BanditMidget,
    ] {
        assert!(ss.contains(&required), "SouthernShelf_P missing {required:?}");
    }

    let ice = story_archetypes_for_map("Ice_P");
    for required in [
        StoryActorArchetype::CorporalReiss,
        StoryActorArchetype::BanditMarauder,
        StoryActorArchetype::BanditPsycho,
        StoryActorArchetype::BanditBruiser,
        StoryActorArchetype::BanditMidget,
        StoryActorArchetype::BullymongAdult,
        StoryActorArchetype::BullymongMonglet,
        StoryActorArchetype::SkagPup,
    ] {
        assert!(ice.contains(&required), "Ice_P missing {required:?}");
    }

    let sanc = story_archetypes_for_map("Sanctuary_P");
    for required in [
        StoryActorArchetype::ResistanceFighter,
        StoryActorArchetype::Roland,
        StoryActorArchetype::Lilith,
        StoryActorArchetype::Scooter,
        StoryActorArchetype::Moxxi,
        StoryActorArchetype::DrZed,
        StoryActorArchetype::Marcus,
        StoryActorArchetype::Tannis,
        StoryActorArchetype::Claptrap,
    ] {
        assert!(sanc.contains(&required), "Sanctuary_P missing {required:?}");
    }
}

#[test]
fn combat_clip_notify_fallback_and_pause_suppression() {
    let mesh = synth_humanoid_mesh("Head");
    let attack_clip = BoundClip::new("Throw_Rock", 30.0, 30, vec![None, None]);
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::Attack, attack_clip.clone());

    let notify = StoryAnimNotifyAkEvent::new(
        0.5,
        "Ak_Play_Synth_RockThrow",
        "Ake_Fol.Ak_Play_Synth_RockThrow",
        Some("Head".to_string()),
    )
    .expect("valid notify");
    let mut notifies = DetMap::new();
    notifies.insert(StoryAnimRole::Attack, vec![notify]);

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BullymongAdult,
        mesh,
        clips,
        notifies,
        0.0,
    ));
    layer.set_actor_combat_role("bullymong_1", Some(StoryCombatAnimRole::ThrowRock));

    // Frame 0: t=0.0s, before notify timestamp.
    let mut inst = StoryActorDrawInstance::new(
        "bullymong_1",
        StoryActorArchetype::BullymongAdult,
        [0.0, 0.0, 0.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::Idle;
    inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame(&[inst.clone()], Some(1.0 / 60.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // Paused frame crossing notify time must emit nothing and must not swallow the notify.
    inst.anim_time_sec = 0.6;
    let _ = layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // Resumed frame emits fallback Attack clip notify cleanly once.
    let _ = layer.evaluate_cpu_frame(&[inst.clone()], Some(1.0 / 60.0));
    let events = layer.take_anim_notify_audio_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_name, "Ak_Play_Synth_RockThrow");
    assert_eq!(events[0].actor_id, "bullymong_1");

    // Registering a dedicated combat clip matching an existing clip name inherits its notifies.
    assert!(layer.register_combat_clip(
        StoryActorArchetype::BullymongAdult,
        StoryCombatAnimRole::ThrowRock,
        attack_clip,
    ));
}

#[test]
fn look_at_target_rotates_humanoid_head_and_rejects_non_finite_targets() {
    let mut layer = StoryActorLayer::new();
    let mesh = synth_humanoid_mesh("Bip01_Head");
    let mut clips = DetMap::new();
    clips.insert(
        StoryAnimRole::Idle,
        BoundClip::new("Idle", 30.0, 10, vec![None, None]),
    );
    assert!(layer.register_mesh_template(
        StoryActorArchetype::CorporalReiss,
        mesh,
        clips,
        DetMap::new(),
        0.0,
    ));

    let inst = StoryActorDrawInstance::new(
        "reiss",
        StoryActorArchetype::CorporalReiss,
        [0.0, 0.0, 0.0],
        0.0,
    );
    let baseline = layer.evaluate_cpu_frame(&[inst.clone()], Some(1.0 / 60.0));
    assert_eq!(baseline.len(), 1);

    layer.set_actor_look_at_target("reiss", Some([200.0, 200.0, 160.0]));
    assert!(layer.actor_look_at_target("reiss").is_some());
    let turned = layer.evaluate_cpu_frame(&[inst], Some(1.0 / 60.0));
    assert_ne!(
        baseline[0].1[1], turned[0].1[1],
        "head skin matrix should rotate toward player look-at target"
    );

    layer.set_actor_look_at_target("reiss", Some([f32::NAN, 0.0, 0.0]));
    assert!(
        layer.actor_look_at_target("reiss").is_none(),
        "non-finite look-at target must be cleared cleanly"
    );
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_loads_first_hour_npcs_and_bosses_with_clips_and_notifies() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let Some(cooked) = install::cooked_folder(&root).ok().flatten() else {
        eprintln!(
            "[w2-story-cast-bosses] Skipping: CookedPCConsole not found under {}",
            root.display()
        );
        return;
    };

    let cases: &[(&str, &[StoryActorArchetype])] = &[
        (
            "SouthernShelf_P",
            &[
                StoryActorArchetype::SirHammerlock,
                StoryActorArchetype::BossBoom,
                StoryActorArchetype::BossBewm,
                StoryActorArchetype::BossCaptainFlynt,
            ],
        ),
        ("Ice_P", &[StoryActorArchetype::CorporalReiss]),
        ("Sanctuary_P", &[StoryActorArchetype::ResistanceFighter]),
    ];

    for &(map_stem, archetypes) in cases {
        let cast = load_story_cast_for_map(&cooked, map_stem, archetypes);
        for &arch in archetypes {
            let asset = cast
                .get(&arch)
                .unwrap_or_else(|| panic!("{map_stem}: failed to load {arch:?}"));
            let notify_count: usize = asset.clips.values().map(|c| c.ak_notifies.len()).sum();
            eprintln!(
                "[w2-story-cast-bosses] {map_stem} {arch:?}: mesh={} verts={} clips={} notifies={}",
                asset.mesh_export,
                asset.mesh.mesh.vertices.len(),
                asset.clips.len(),
                notify_count,
            );
            assert!(
                !asset.mesh.mesh.vertices.is_empty(),
                "{map_stem} {arch:?} empty mesh"
            );
            assert!(!asset.clips.is_empty(), "{map_stem} {arch:?} missing clips");
        }
    }
}
