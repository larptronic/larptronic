//! Rhai sandbox for user component behaviors (§8.3, ADR-011).
//!
//! A component script defines optional hooks: `init()`, `on_pin_change(pin, high)` and
//! `on_timer()`. They run with the instance's state bound as `this` (an object map) and see
//! a small API: `read(pin)` (V), `is_high(pin)`, `drive(pin, volts)`, `release(pin)`,
//! `timer(ms)`, `now_ms()`, `param(name)`, `show(text)` (display rows, `\n`-separated) and
//! `print(...)`. No I/O, no imports, no clock:
//! a hook's effects are exactly its [`Io`] outputs, so runs are deterministic. Every hook
//! call has an operation budget; exceeding it is an error the caller turns into a fault.

pub use rhai::{AST, Dynamic};
use rhai::{CallFnOptions, Engine, EvalAltResult, Map, Scope};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Operations one hook call may run (§8.3 default).
pub const MAX_OPERATIONS: u64 = 100_000;

/// What a hook sees and what it asked for.
#[derive(Debug, Clone, Default)]
pub struct Io {
    pub now_ms: f64,
    /// Voltage at each pin of the component.
    pub volts: BTreeMap<String, f64>,
    /// Logic-high threshold for `is_high`.
    pub vih: f64,
    pub params: BTreeMap<String, f64>,
    /// Out: pins to drive (`Some(volts)`) or release (`None`), in call order.
    pub drives: Vec<(String, Option<f64>)>,
    /// Out: `timer(ms)` request (the last call wins).
    pub timer_ms: Option<f64>,
    /// Out: text from `print`.
    pub printed: String,
    /// Out: `show(text)` request, the component's display text (the last call wins).
    pub shown: Option<String>,
}

pub enum Hook<'a> {
    Init,
    PinChange(&'a str, bool),
    Timer,
}

impl Hook<'_> {
    fn name(&self) -> &'static str {
        match self {
            Hook::Init => "init",
            Hook::PinChange(..) => "on_pin_change",
            Hook::Timer => "on_timer",
        }
    }
}

pub struct ScriptHost {
    engine: Engine,
    io: Arc<Mutex<Io>>,
}

type Res<T> = Result<T, Box<EvalAltResult>>;

fn pin_volts(io: &Io, pin: &str) -> Res<f64> {
    io.volts
        .get(pin)
        .copied()
        .ok_or_else(|| format!("unknown pin `{pin}`").into())
}

impl Default for ScriptHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptHost {
    pub fn new() -> Self {
        let io = Arc::new(Mutex::new(Io::default()));
        let mut engine = Engine::new();
        engine
            .set_max_operations(MAX_OPERATIONS)
            .set_max_call_levels(32)
            .set_max_expr_depths(64, 32)
            .set_max_string_size(4096)
            .set_max_array_size(1024)
            .set_max_map_size(256);
        engine.disable_symbol("eval");
        let at = |io: &Arc<Mutex<Io>>| io.clone();
        let i = at(&io);
        engine.register_fn("read", move |pin: &str| -> Res<f64> {
            pin_volts(&i.lock().unwrap(), pin)
        });
        let i = at(&io);
        engine.register_fn("is_high", move |pin: &str| -> Res<bool> {
            let io = i.lock().unwrap();
            Ok(pin_volts(&io, pin)? >= io.vih)
        });
        let drive = |io: &Arc<Mutex<Io>>| {
            let i = io.clone();
            move |pin: &str, v: f64| -> Res<()> {
                let mut io = i.lock().unwrap();
                pin_volts(&io, pin)?;
                if !v.is_finite() {
                    return Err(format!("drive(`{pin}`): {v} is not a voltage").into());
                }
                io.drives.push((pin.into(), Some(v)));
                Ok(())
            }
        };
        let d = drive(&io);
        engine.register_fn("drive", move |pin: &str, v: i64| d(pin, v as f64));
        engine.register_fn("drive", drive(&io));
        let i = at(&io);
        engine.register_fn("release", move |pin: &str| -> Res<()> {
            let mut io = i.lock().unwrap();
            pin_volts(&io, pin)?;
            io.drives.push((pin.into(), None));
            Ok(())
        });
        let timer = |io: &Arc<Mutex<Io>>| {
            let i = io.clone();
            move |ms: f64| -> Res<()> {
                if !(ms.is_finite() && ms >= 0.0) {
                    return Err(format!("timer({ms}): needs a delay ≥ 0 ms").into());
                }
                i.lock().unwrap().timer_ms = Some(ms);
                Ok(())
            }
        };
        let t = timer(&io);
        engine.register_fn("timer", move |ms: i64| t(ms as f64));
        engine.register_fn("timer", timer(&io));
        let i = at(&io);
        engine.register_fn("show", move |text: &str| {
            i.lock().unwrap().shown = Some(text.into());
        });
        let i = at(&io);
        engine.register_fn("now_ms", move || i.lock().unwrap().now_ms);
        let i = at(&io);
        engine.register_fn("param", move |name: &str| -> Res<f64> {
            i.lock()
                .unwrap()
                .params
                .get(name)
                .copied()
                .ok_or_else(|| format!("unknown param `{name}`").into())
        });
        let i = at(&io);
        engine.on_print(move |s| {
            let mut io = i.lock().unwrap();
            io.printed.push_str(s);
            io.printed.push('\n');
        });
        let i = at(&io);
        engine.on_debug(move |s, _, _| {
            let mut io = i.lock().unwrap();
            io.printed.push_str(s);
            io.printed.push('\n');
        });
        Self { engine, io }
    }

    pub fn compile(&self, src: &str) -> Result<AST, String> {
        self.engine.compile(src).map_err(|e| e.to_string())
    }

    /// Syntax check with a shared host, for validating component definitions.
    pub fn check(src: &str) -> Result<(), String> {
        static HOST: std::sync::OnceLock<ScriptHost> = std::sync::OnceLock::new();
        HOST.get_or_init(ScriptHost::new).compile(src).map(drop)
    }

    /// Fresh instance state: the object map bound as `this`.
    pub fn new_state() -> Dynamic {
        Dynamic::from_map(Map::new())
    }

    /// Runs `hook` if the script defines it. Returns the outputs, or the error that faults
    /// the component (budget exceeded, runtime error).
    pub fn call(&self, ast: &AST, state: &mut Dynamic, hook: Hook, io: Io) -> Result<Io, String> {
        let name = hook.name();
        if !ast.iter_functions().any(|f| f.name == name) {
            return Ok(io);
        }
        *self.io.lock().unwrap() = io;
        let options = CallFnOptions::new().eval_ast(false).bind_this_ptr(state);
        let mut scope = Scope::new();
        let result = match hook {
            Hook::PinChange(pin, high) => self.engine.call_fn_with_options::<Dynamic>(
                options,
                &mut scope,
                ast,
                name,
                (pin.to_string(), high),
            ),
            _ => self
                .engine
                .call_fn_with_options::<Dynamic>(options, &mut scope, ast, name, ()),
        };
        let io = std::mem::take(&mut *self.io.lock().unwrap());
        match result {
            Ok(_) => Ok(io),
            Err(e) if matches!(*e, EvalAltResult::ErrorTooManyOperations(_)) => Err(format!(
                "{name}() exceeded its budget of {MAX_OPERATIONS} operations"
            )),
            Err(e) => Err(format!("{name}(): {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io() -> Io {
        Io {
            volts: [("IN".into(), 3.3), ("OUT".into(), 0.0)].into(),
            vih: 2.0,
            params: [("period_ms".into(), 10.0)].into(),
            ..Io::default()
        }
    }

    #[test]
    fn hooks_see_pins_and_keep_state() {
        let host = ScriptHost::new();
        let ast = host
            .compile(
                r#"
                fn init() { this.n = 0; timer(param("period_ms")); }
                fn on_pin_change(pin, high) {
                    this.n += 1;
                    if is_high("IN") { drive("OUT", 5) } else { release("OUT") }
                    print(`${pin} ${high} ${this.n}`);
                }"#,
            )
            .unwrap();
        let mut state = ScriptHost::new_state();
        let out = host.call(&ast, &mut state, Hook::Init, io()).unwrap();
        assert_eq!(out.timer_ms, Some(10.0));
        let out = host
            .call(&ast, &mut state, Hook::PinChange("IN", true), io())
            .unwrap();
        assert_eq!(out.drives, [("OUT".to_string(), Some(5.0))]);
        assert_eq!(out.printed, "IN true 1\n");
        // No on_timer hook: nothing runs.
        assert!(
            host.call(&ast, &mut state, Hook::Timer, io())
                .unwrap()
                .drives
                .is_empty()
        );
    }

    #[test]
    fn budget_and_errors_fault_without_panicking() {
        let host = ScriptHost::new();
        let ast = host.compile("fn on_timer() { loop {} }").unwrap();
        let err = host
            .call(&ast, &mut ScriptHost::new_state(), Hook::Timer, io())
            .unwrap_err();
        assert!(err.contains("budget"), "{err}");
        let ast = host.compile(r#"fn init() { drive("NOPE", 1.0) }"#).unwrap();
        let err = host
            .call(&ast, &mut ScriptHost::new_state(), Hook::Init, io())
            .unwrap_err();
        assert!(err.contains("unknown pin `NOPE`"), "{err}");
        assert!(host.compile("fn init( {").is_err());
        assert!(host.compile(r#"fn init() { eval("1") }"#).is_err());
    }
}
