use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

pub mod powerpoint;

pub trait AppBridge: Send + Sync {
    fn call(&self, method: &str, args_json: &str) -> Result<String, String>;
}

#[derive(Clone, Default)]
pub struct BridgeRegistry {
    bridges: Arc<RwLock<BTreeMap<String, Arc<dyn AppBridge>>>>,
}

impl BridgeRegistry {
    #[must_use]
    pub fn register(
        &self,
        name: impl Into<String>,
        bridge: impl AppBridge + 'static,
    ) -> BridgeHandle {
        let name = name.into();
        let bridge: Arc<dyn AppBridge> = Arc::new(bridge);
        self.bridges
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(name.clone(), bridge.clone());
        BridgeHandle {
            registry: self.clone(),
            name,
            bridge,
        }
    }

    pub(crate) fn call(&self, name: &str, method: &str, args_json: &str) -> Result<String, String> {
        let bridge = self
            .bridges
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(name)
            .cloned()
            .ok_or_else(|| format!("application bridge {name:?} is unsupported"))?;
        bridge.call(method, args_json)
    }
}

pub struct BridgeHandle {
    registry: BridgeRegistry,
    name: String,
    bridge: Arc<dyn AppBridge>,
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        let mut bridges = self
            .registry
            .bridges
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let remove = bridges
            .get(&self.name)
            .is_some_and(|current| Arc::ptr_eq(current, &self.bridge));
        if remove {
            bridges.remove(&self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppBridge, BridgeRegistry};

    struct Reply(&'static str);

    impl AppBridge for Reply {
        fn call(&self, _method: &str, _args_json: &str) -> Result<String, String> {
            Ok(self.0.into())
        }
    }

    #[test]
    fn bridge_handle_controls_registration_lifetime() {
        let registry = BridgeRegistry::default();
        assert!(
            registry
                .call("demo", "state", "{}")
                .unwrap_err()
                .contains("unsupported")
        );

        let handle = registry.register("demo", Reply("first"));
        assert_eq!(registry.call("demo", "state", "{}"), Ok("first".into()));
        drop(handle);
        assert!(
            registry
                .call("demo", "state", "{}")
                .unwrap_err()
                .contains("unsupported")
        );
    }

    #[test]
    fn older_handle_does_not_remove_replacement() {
        let registry = BridgeRegistry::default();
        let first = registry.register("demo", Reply("first"));
        let second = registry.register("demo", Reply("second"));

        drop(first);
        assert_eq!(registry.call("demo", "state", "{}"), Ok("second".into()));
        drop(second);
        assert!(
            registry
                .call("demo", "state", "{}")
                .unwrap_err()
                .contains("unsupported")
        );
    }
}
