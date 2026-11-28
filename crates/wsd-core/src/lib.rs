pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn reports_the_workspace_version() {
        assert_eq!(VERSION, "0.1.0");
    }
}
