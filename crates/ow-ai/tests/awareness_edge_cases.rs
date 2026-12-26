//! Edge-case tests for `ow-ai` awareness iterators and bounds guards.
//!
//! Synthetic fixtures only. AI-assisted (Antigravity / swarm worker w27-ow-ai-attr-bal).

use ow_ai::awareness::iterators::{
    calc_can_fire, calc_distances, calc_exposure, calc_threat, prioritize,
};
use ow_ai::awareness::{
    ActorFacts, ActorKind, Component, Exposure, Opinion, Prioritizer, Record, Senses, Settings,
    dot_unit,
};
use ow_core::units::Rotator;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;
use ow_vm::error::VmError;

const PAWN: ActorKind = ActorKind::Pawn {
    controlled: true,
    driving: false,
    weapon_seat: false,
};

struct StubSenses {
    exposure: f32,
    targeted_by: Option<i32>,
}

impl Senses for StubSenses {
    fn facts(&mut self, _actor: ObjRef) -> Result<ActorFacts, VmError> {
        Ok(ActorFacts::new([0.0, 0.0, 0.0], Rotator::default(), PAWN))
    }

    fn opinion(&mut self, _pawn: ObjRef, _other: ObjRef) -> Result<Opinion, VmError> {
        Ok(Opinion::Enemy)
    }

    fn exposure(&mut self, _viewer: ObjRef, _target: ObjRef) -> Result<f32, VmError> {
        Ok(self.exposure)
    }

    fn targetables(&mut self) -> Result<Vec<ObjRef>, VmError> {
        Ok(Vec::new())
    }

    fn targeted_by(&mut self, _actor: ObjRef) -> Result<i32, VmError> {
        Ok(self.targeted_by.unwrap_or(0))
    }

    fn targeted_by_if_countable(&mut self, _actor: ObjRef) -> Result<Option<i32>, VmError> {
        Ok(self.targeted_by)
    }

    fn tested_actor(&mut self, actor: ObjRef) -> Result<ObjRef, VmError> {
        Ok(actor)
    }

    fn is_registered(&mut self, _actor: ObjRef) -> Result<bool, VmError> {
        Ok(true)
    }
}

fn make_component(prioritization: Vec<(Prioritizer, f32)>) -> Component {
    let mut space = ObjectSpace::new();
    let class = space.classes.define("Toy.ToyActor", None, vec![]).unwrap();
    let pawn = space.alloc(class, "ToyPawn", None, Origin::Runtime).unwrap();
    let target = space.alloc(class, "ToyTarget", None, Origin::Runtime).unwrap();

    let mut settings = Settings::live_bullymong(50.0);
    settings.prioritization = prioritization;
    let mut c = Component::new(pawn, settings);
    let mut rec = Record::new(target);
    rec.priority = 0.25;
    c.records.push(rec);
    c
}

#[test]
fn out_of_bounds_record_indices_do_not_panic() {
    let mut c = make_component(vec![]);
    let mut s = StubSenses {
        exposure: 1.0,
        targeted_by: Some(0),
    };
    calc_can_fire(&mut c, 99);
    assert!(calc_distances(&mut c, &mut s, 99).is_err());
    assert!(calc_exposure(&mut c, &mut s, 1.0, 99).is_err());
    assert!(calc_threat(&mut c, &mut s, 1.0, 99).is_err());
    assert!(prioritize(&mut c, &mut s, 99).is_err());
}

#[test]
fn non_finite_exposure_is_refused() {
    let mut c = make_component(vec![]);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut s = StubSenses {
            exposure: bad,
            targeted_by: Some(0),
        };
        assert!(calc_exposure(&mut c, &mut s, 2.0, 0).is_err());
    }
    assert_eq!(c.records[0].exposure, Exposure::None);
}

#[test]
fn prioritize_handles_zero_weights_zero_divisors_and_infinite_weight() {
    let mut c = make_component(vec![(Prioritizer::Exposed, 0.0)]);
    let mut s = StubSenses {
        exposure: 1.0,
        targeted_by: Some(0),
    };
    prioritize(&mut c, &mut s, 0).unwrap();
    assert_eq!(c.records[0].priority, 0.25);

    // 0.0 / 0.0 in Nearby follows ordered SSE clamp -> 1.0 without panicking.
    let mut c = make_component(vec![(Prioritizer::Nearby { max_distance: 0.0 }, 1.0)]);
    prioritize(&mut c, &mut s, 0).unwrap();
    assert_eq!(c.records[0].priority, 1.0);

    // Idle with uncountable actor returns 1.0 directly.
    let mut s_none = StubSenses {
        exposure: 1.0,
        targeted_by: None,
    };
    let mut c = make_component(vec![(Prioritizer::Idle { max_targeting: None }, 1.0)]);
    prioritize(&mut c, &mut s_none, 0).unwrap();
    assert_eq!(c.records[0].priority, 1.0);

    // Infinite weight causes NaN (Inf / Inf) which must be refused.
    let mut c = make_component(vec![(Prioritizer::Previous, f32::INFINITY)]);
    assert!(prioritize(&mut c, &mut s, 0).is_err());
}

#[test]
fn dot_unit_returns_zero_for_zero_or_non_finite_vectors() {
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]), 0.0);
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]), 0.0);
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0]), 0.0);
}
