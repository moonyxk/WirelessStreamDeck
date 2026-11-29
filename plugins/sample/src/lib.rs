wit_bindgen::generate!({
    world: "plugin",
    path: "../../crates/wsd-actions/wit/plugin.wit",
});

struct SamplePlugin;

impl Guest for SamplePlugin {
    fn execute(action_id: String, settings_json: String) -> Result<String, String> {
        match action_id.as_str() {
            "echo" => Ok(format!("sample-plugin: {settings_json}")),
            "status" => Ok("sample plugin ready".into()),
            _ => Err(format!("unknown sample action {action_id}")),
        }
    }

    fn status() -> String {
        "sample plugin ready".into()
    }
}

export!(SamplePlugin);
