#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_plugin_notifications::{
    Notifications, NotificationsPlugin,
    modules::notifications::{ChannelArgs, PostArgs},
};
use perigee_types::ModuleFault;
use std::sync::{Arc, Mutex};
#[derive(Default)]
struct Fake(Mutex<Vec<String>>);
impl Notifications for Fake {
    fn permission(&self, prompt: bool) -> Result<String, ModuleFault> {
        assert!(!prompt);
        Ok("granted".into())
    }
    fn channel(&self, _: ChannelArgs) -> Result<bool, ModuleFault> {
        Ok(true)
    }
    fn post(&self, a: PostArgs) -> Result<bool, ModuleFault> {
        self.0.lock().unwrap().push(a.id);
        Ok(true)
    }
    fn cancel(&self, _: String) -> Result<bool, ModuleFault> {
        Ok(true)
    }
}
#[test]
fn renderer_free_post_requires_grant_and_prompt_requires_ui() {
    let source = r#"--!strict
local ui = require("@perigee/std")
local n = require("@perigee/notifications")
return function()
    ui.spawn(function()
        local ok, err = pcall(function() ui.await(n.request()) end)
        assert(not ok and err.code == "unavailable")
        assert(ui.await(n.status()) == "granted")
        assert(ui.await(n.channel({id="news",name="News"})))
        assert(ui.await(n.post({id="one",channel="news",title="Title",body="",route="inbox",params={id="1"}})))
    end)
    return ui.Show({when=function() return false end,render=function() error("unreachable") end})
end"#;
    for allowed in [true, false] {
        let calls = Arc::new(Fake::default());
        let (mut engine, _, _) = host::start(
            NotificationsPlugin::new(calls.clone()),
            source,
            &["notifications.use"],
            allowed,
        );
        for _ in 0..50000 {
            engine.settle();
            if !calls.0.lock().unwrap().is_empty()
                || engine.handle.usage().headless_contexts.used == 0
            {
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(calls.0.lock().unwrap().len(), usize::from(allowed));
    }
}
