use std::path::{Component, Path, PathBuf};

pub fn asset_path(directory: &Path, file_name: &str) -> Result<PathBuf, String> {
    if file_name.is_empty()
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains('\0')
    {
        return Err("asset file name must be a single local file name".into());
    }
    let mut components = Path::new(file_name).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err("asset file name must be a single local file name".into());
    }
    Ok(directory.join(file_name))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::asset_path;

    #[test]
    fn asset_names_stay_inside_the_asset_directory() {
        let directory = Path::new("assets");
        assert_eq!(
            asset_path(directory, "a1b2.png").unwrap(),
            directory.join("a1b2.png")
        );
        for invalid in [
            "",
            ".",
            "..",
            "../secret.json",
            "nested/image.png",
            r"..\secret.json",
            r"C:\secret.json",
            "/tmp/secret",
        ] {
            assert!(asset_path(directory, invalid).is_err(), "{invalid}");
        }
    }
}
