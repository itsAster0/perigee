#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_plugin_background::{BackgroundPlugin, Outcome};
const IDLE: &str = r#"--!strict
local ui = require("@perigee/std")
local bg = require("@perigee/background")
return function()
    return ui.Show({when=function() return false end,render=function() error("unreachable") end})
end"#;

#[test]
fn completion_grant_and_termination() {
    for (finish, allowed, cancel, expected) in [
        (true, true, false, Outcome::retry("")),
        (true, false, false, Outcome::failure("denied")),
        (false, true, true, Outcome::failure("cancelled")),
        (false, true, false, Outcome::failure("deadline")),
    ] {
        let (plugin, rx) = BackgroundPlugin::invocation();
        let source = if finish {
            IDLE.replace(
                "return ui.Show",
                r#"bg.finish({result="retry"})
 return ui.Show"#,
            )
        } else {
            IDLE.to_string()
        };
        let (mut engine, id, clock) = host::start(plugin, &source, &["background.use"], allowed);
        engine.settle();
        if !finish {
            assert!(rx.try_recv().is_err());
            if cancel {
                engine.handle.cancel_headless(id).unwrap()
            } else {
                clock.advance(5001)
            }
            engine.settle();
        }
        assert_eq!(rx.try_recv().unwrap(), expected);
        assert!(rx.try_recv().is_err());
        assert_eq!(engine.handle.usage().wire_bytes.peak, 0);
        assert_eq!(engine.handle.usage().ui_contexts.peak, 0);
    }
}

/// Anywhere in the pack, also without debug: the log names the module and the grant.
#[test]
fn a_refused_module_is_named_in_the_log() {
    let local = r#"local bg = require("@perigee/background")
"#;
    let inside = IDLE
        .replace(local, "")
        .replace("return ui.Show", &format!("{local} return ui.Show"));
    for source in [IDLE.to_owned(), inside] {
        let (plugin, rx) = BackgroundPlugin::invocation();
        let (mut engine, _, _) = host::start(plugin, &source, &["background.use"], false);
        engine.settle();
        assert_eq!(rx.try_recv().unwrap(), Outcome::failure("denied"));
        let why = host::FAILURE.take();
        let expected = "can't import `@perigee/background`: missing grant `background.use`";
        assert!(why.contains(expected), "{why}");
    }
}

#[test]
fn manage_grant_gates_upsert_list_and_cancel() {
    use perigee_plugin_background::{Scheduler, modules::background::*};
    use perigee_types::ModuleFault;
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Schedule(Mutex<Vec<String>>);
    impl Scheduler for Schedule {
        fn register(&self, job: RegisterArgs) -> Result<bool, ModuleFault> {
            self.0.lock().unwrap().push(job.handler);
            Ok(true)
        }
        fn cancel(&self, id: String) -> Result<bool, ModuleFault> {
            self.0.lock().unwrap().push(id);
            Ok(true)
        }
        fn list(&self) -> Result<ListResult, ModuleFault> {
            Ok(vec![ListResultItem {
                id: "news".into(),
                handler: "fetch".into(),
                network: true,
                interval_ms: 900000.0,
                last_ms: 1234.0,
                result: "success".into(),
                error: String::new(),
                scheduled: true,
            }])
        }
    }
    let source = IDLE.replace(
        "return ui.Show",
        r#"
    ui.spawn(function()
        assert(ui.await(bg.register({id="news",handler="once"})))
        assert(ui.await(bg.register({id="news",handler="fetch",network=true,interval_ms=900000})))
        local records = ui.await(bg.list())
        assert(records[1].last_ms == 1234 and records[1].result == "success")
        ui.await(bg.cancel({id="news"}))
    end)
    return ui.Show"#,
    );
    for manage in [true, false] {
        let scheduler = Arc::new(Schedule::default());
        let mut grants = vec!["background.use"];
        if manage {
            grants.push("background.manage")
        }
        let (mut engine, _, _) = host::start(
            BackgroundPlugin::new(scheduler.clone()),
            &source,
            &grants,
            true,
        );
        for _ in 0..50_000 {
            engine.settle();
            if !manage || scheduler.0.lock().unwrap().len() == 3 {
                break;
            }
            std::thread::yield_now();
        }
        let calls = scheduler.0.lock().unwrap();
        if manage {
            assert_eq!(*calls, ["once", "fetch", "news"])
        } else {
            assert!(calls.is_empty())
        }
    }
}
