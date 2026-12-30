//! Generic Ruffle `ExternalInterface` <-> `ow-vm` `WillowGFxMovie` callback bridge.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Routes Scaleform ActionScript `MovieCallback` events
//! (`ExternalInterface.call`, `fscommand`, CLIK widget lifecycle, `gfxProcessSound`) directly into
//! UnrealScript methods on a bound `ow-vm` movie object (`ObjRef`), recording explicit telemetry
//! and diagnostics instead of silently discarding errors or requiring per-menu Rust boilerplate.
//!
//! **Verification status (`AGENTS.md` Rule 7):** Callback-to-UnrealScript dispatch mapping follows
//! `docs/verification/NATIVE_GFX_BRIDGE.md` and remains **`UNVERIFIED`** in the running game.

use ow_core::num::trunc_i32_f64;
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_ui::movie::{AsValue, MovieCallback};
use ow_vm::api::Vm;

/// Hard upper bound on callbacks dispatched into `ow-vm` during a single frame.
pub const MAX_GFX_VM_CALLS_PER_FRAME: usize = 64;

/// Explicit diagnostic record for any callback that could not be dispatched to `ow-vm`
/// (zero silent `let _ =` swallowing; `docs/LANE_BRIEF.md` Rule 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GfxVmDispatchFailure {
    pub method: String,
    pub reason: String,
}

/// Per-frame telemetry emitted by [`GfxVmBridge::dispatch_callbacks`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GfxVmDispatchReport {
    pub dispatched_ok: usize,
    pub skipped_unmapped: usize,
    pub sound_events: Vec<String>,
    pub failures: Vec<GfxVmDispatchFailure>,
    pub truncated_by_budget: usize,
}

/// Converts a Scaleform ActionScript [`AsValue`] to an `ow-object` [`Value`] for UnrealScript calls.
pub fn as_value_to_vm_value(val: &AsValue) -> Value {
    match val {
        AsValue::Undefined | AsValue::Null => Value::None,
        AsValue::Bool(b) => Value::Bool(*b),
        AsValue::Number(n) => {
            if !n.is_finite() {
                Value::Float(0.0)
            } else {
                let trunc = trunc_i32_f64(*n);
                if (f64::from(trunc) - *n).abs() <= 1e-9 {
                    Value::Int(trunc)
                } else {
                    Value::Float(*n as f32)
                }
            }
        }
        AsValue::String(s) => Value::Str(s.as_str().into()),
        AsValue::Object(_) | AsValue::Array(_) | AsValue::Record(_) | _ => Value::None,
    }
}

/// Stateful generic bridge routing one Scaleform movie's callbacks to a bound `ow-vm` class/object.
#[derive(Debug, Clone)]
pub struct GfxVmBridge {
    /// Script class prefix used to resolve `ExternalInterface.call(method, ...)` functions
    /// (for example `"WillowGame.WillowHUDGFxMovie"`).
    pub movie_class_path: String,
    /// Optional live movie `ObjRef` passed as `self` (`this`) to `Vm::call`.
    pub movie_obj: Option<ObjRef>,
    /// Maximum callbacks executed per frame (`<= MAX_GFX_VM_CALLS_PER_FRAME`).
    pub max_calls_per_frame: usize,
}

impl GfxVmBridge {
    pub fn new(movie_class_path: impl Into<String>, movie_obj: Option<ObjRef>) -> Self {
        Self {
            movie_class_path: movie_class_path.into(),
            movie_obj,
            max_calls_per_frame: MAX_GFX_VM_CALLS_PER_FRAME,
        }
    }

    /// Dispatches a batch of drained [`MovieCallback`] events into `vm`, returning a complete
    /// diagnostic report with zero silent drops.
    pub fn dispatch_callbacks(&self, vm: &mut Vm, callbacks: &[MovieCallback]) -> GfxVmDispatchReport {
        let mut report = GfxVmDispatchReport::default();
        let budget = self.max_calls_per_frame.min(MAX_GFX_VM_CALLS_PER_FRAME);

        for (idx, cb) in callbacks.iter().enumerate() {
            if idx >= budget {
                report.truncated_by_budget = callbacks.len().saturating_sub(idx);
                break;
            }
            match cb {
                MovieCallback::ExternalInterface { method, args } => {
                    self.invoke_script_method(
                        vm,
                        method,
                        args.iter().map(as_value_to_vm_value).collect(),
                        &mut report,
                    );
                }
                MovieCallback::FsCommand { command, arg } => {
                    self.invoke_script_method(
                        vm,
                        command,
                        vec![Value::Str(arg.as_str().into())],
                        &mut report,
                    );
                }
                MovieCallback::ClikWidgetInitialized {
                    widget_name,
                    widget_path,
                    ..
                } => {
                    self.invoke_script_method(
                        vm,
                        "WidgetInitialized",
                        vec![
                            Value::Str(widget_name.as_str().into()),
                            Value::Str(widget_path.as_str().into()),
                        ],
                        &mut report,
                    );
                }
                MovieCallback::ClikWidgetUnloaded {
                    widget_name,
                    widget_path,
                    ..
                } => {
                    self.invoke_script_method(
                        vm,
                        "WidgetUnloaded",
                        vec![
                            Value::Str(widget_name.as_str().into()),
                            Value::Str(widget_path.as_str().into()),
                        ],
                        &mut report,
                    );
                }
                MovieCallback::ProcessSound { event_name } => {
                    report.sound_events.push(event_name.clone());
                }
                _ => {
                    report.skipped_unmapped += 1;
                }
            }
        }
        report
    }

    fn invoke_script_method(
        &self,
        vm: &mut Vm,
        method: &str,
        args: Vec<Value>,
        report: &mut GfxVmDispatchReport,
    ) {
        if method.is_empty() {
            report.failures.push(GfxVmDispatchFailure {
                method: String::new(),
                reason: "empty callback method name".to_string(),
            });
            return;
        }
        let full_path = format!("{}.{method}", self.movie_class_path);
        match vm.find_function_if_any(&full_path) {
            Ok(Some(func_id)) => match vm.call(func_id, self.movie_obj, args) {
                Ok(_) => report.dispatched_ok += 1,
                Err(e) => report.failures.push(GfxVmDispatchFailure {
                    method: full_path,
                    reason: format!("{e}"),
                }),
            },
            Ok(None) => {
                report.skipped_unmapped += 1;
            }
            Err(e) => {
                report.failures.push(GfxVmDispatchFailure {
                    method: full_path,
                    reason: format!("lookup error: {e}"),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_as_values_deterministically() {
        assert_eq!(as_value_to_vm_value(&AsValue::Bool(true)), Value::Bool(true));
        assert_eq!(as_value_to_vm_value(&AsValue::Number(42.0)), Value::Int(42));
        assert_eq!(as_value_to_vm_value(&AsValue::Number(3.25)), Value::Float(3.25));
        assert_eq!(as_value_to_vm_value(&AsValue::Number(f64::NAN)), Value::Float(0.0));
        assert_eq!(
            as_value_to_vm_value(&AsValue::String("synth".to_string())),
            Value::Str("synth".into())
        );
        assert_eq!(as_value_to_vm_value(&AsValue::Null), Value::None);
    }
}
