use assert_cmd::cargo::cargo_bin_cmd;

#[test]
fn validates_both_selectors_before_accessing_the_desktop() {
    for args in [
        vec!["cooperate", "12", ">", "--expect", "button"],
        vec![
            "--json",
            "cooperate",
            "12",
            "button",
            "--expect",
            ">",
            "--shared",
        ],
    ] {
        cargo_bin_cmd!("gentle-view").args(args).assert().code(1).stdout("").stderr(
            "gentle-view: selector is empty: write a role (button), a name (name=\"Save\") or both (button[name=\"Save\"])\n",
        );
    }
}
