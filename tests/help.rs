//! An update is only put in place if the new version answers to `help`, so that has to work on every system.

#[test]
fn says_what_it_is_to_the_updater() {
    let said = std::process::Command::new(env!("CARGO_BIN_EXE_onramp")).arg("help").output().unwrap();
    assert!(said.status.success() && String::from_utf8_lossy(&said.stdout).contains("onramp"), "{said:?}");
}
