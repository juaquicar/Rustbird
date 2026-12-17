//! Run only under scripts/test-keyring.sh, never on a developer's real D-Bus.
use rustbird::{
    Result,
    vault::{Action, run},
};

#[test]
#[ignore = "scripts/test-keyring.sh creates a disposable D-Bus session and keyring"]
fn isolated_secret_service() -> Result<()> {
    assert_eq!(
        std::env::var("RUSTBIRD_TEST_VAULT").as_deref(),
        Ok("isolated")
    );
    let call = |slot: &str, action| run(format!("isolated-test-{slot}"), action, |_| true);
    assert!(call("one", Action::Read)?.is_none());
    call("one", Action::Write("primera".into()))?;
    assert_eq!(call("one", Action::Read)?.as_deref(), Some("primera"));
    assert!(call("other", Action::Read)?.is_none());
    call("one", Action::Write("segunda".into()))?;
    assert_eq!(call("one", Action::Read)?.as_deref(), Some("segunda"));
    call("one", Action::Clear)?;
    assert!(call("one", Action::Read)?.is_none());
    Ok(())
}
