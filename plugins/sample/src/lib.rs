struct SamplePlugin;

impl wsd_plugin_sdk::Plugin for SamplePlugin {
    fn execute(action_id: String, settings_json: String) -> Result<String, String> {
        match action_id.as_str() {
            "echo" => Ok(format!("sample-plugin: {settings_json}")),
            "status" => Ok("sample plugin ready".into()),
            _ => Err(format!("unknown sample action {action_id}")),
        }
    }

    fn status(_action_id: String, _settings_json: String) -> Result<String, String> {
        Ok("sample plugin ready".into())
    }

    fn options(
        action_id: String,
        field: String,
        _settings_json: String,
        query: String,
    ) -> Result<Vec<(String, String)>, String> {
        if action_id != "echo" || field != "choice" {
            return Err(format!("unknown sample options field {action_id}.{field}"));
        }
        let query = query.to_ascii_lowercase();
        Ok([("alpha", "Alpha"), ("beta", "Beta")]
            .into_iter()
            .filter(|(_, label)| label.to_ascii_lowercase().contains(&query))
            .map(|(value, label)| (value.into(), label.into()))
            .collect())
    }
}

wsd_plugin_sdk::export_plugin!(SamplePlugin);
