//! Helpers for implementing `wsd:plugin@0.2.0` components.

use serde::Serialize;
use serde::de::DeserializeOwned;

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub mod bindings {
    wit_bindgen::generate!({
        world: "plugin",
        path: "../wsd-actions/wit/plugin.wit",
        pub_export_macro: true,
    });
}

pub use bindings::export as __export_plugin;
pub use bindings::wsd::plugin::host_bridge;
pub use bindings::wsd::plugin::host_input;
pub use bindings::wsd::plugin::host_net;
pub use bindings::wsd::plugin::host_storage;

pub trait Plugin {
    fn execute(action_id: String, settings_json: String) -> Result<String, String>;

    fn status(_action_id: String, _settings_json: String) -> Result<String, String> {
        Ok(String::new())
    }

    fn options(
        _action_id: String,
        _field: String,
        _settings_json: String,
        _query: String,
    ) -> Result<Vec<(String, String)>, String> {
        Ok(Vec::new())
    }
}

pub fn parse_settings<T: DeserializeOwned>(settings_json: &str) -> Result<T, String> {
    serde_json::from_str(settings_json).map_err(|error| format!("invalid plugin settings: {error}"))
}

pub fn json_text<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| format!("could not encode plugin result: {error}"))
}

#[macro_export]
macro_rules! export_plugin {
    ($plugin:ident) => {
        impl $crate::__private::Guest for $plugin {
            fn execute(
                action_id: String,
                settings_json: String,
            ) -> Result<String, String> {
                <$plugin as $crate::Plugin>::execute(action_id, settings_json)
            }

            fn status(
                action_id: String,
                settings_json: String,
            ) -> Result<String, String> {
                <$plugin as $crate::Plugin>::status(action_id, settings_json)
            }

            fn options(
                action_id: String,
                field: String,
                settings_json: String,
                query: String,
            ) -> Result<Vec<(String, String)>, String> {
                <$plugin as $crate::Plugin>::options(
                    action_id,
                    field,
                    settings_json,
                    query,
                )
            }
        }

        $crate::__export_plugin!($plugin with_types_in $crate::bindings);
    };
}

#[doc(hidden)]
pub mod __private {
    pub use super::bindings::Guest;
}
