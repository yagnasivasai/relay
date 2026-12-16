use super::*;

#[test]
#[ignore = "writes and removes a dedicated Windows Credential Manager fixture"]
fn windows_credentials_round_trip() -> Result<()> {
    let unique = format!(
        "test-fixture-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    );
    let store = WindowsPassword::new(&unique, "loopback.invalid", 22, "test", None);
    assert!(store.load()?.is_none());
    struct Cleanup<'a>(&'a WindowsPassword);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.forget();
        }
    }
    let cleanup = Cleanup(&store);
    let fixture_value = format!("{:032x}", rand::random::<u128>());
    let result = (|| -> Result<()> {
        store.save(&fixture_value)?;
        assert!(
            store
                .load()?
                .is_some_and(|value| value.as_str() == fixture_value)
        );
        Ok(())
    })();
    store.forget()?;
    drop(cleanup);
    result?;
    assert!(store.load()?.is_none());
    Ok(())
}
