//! `assets/library/catalog.ron` must mirror `Catalog::builtin()`.
//! Regenerate with `BY_LIBRARY_BLESS=1 cargo test -p by-library --test catalog_file`.

use by_library::{CATALOG_RON, Catalog};

#[test]
fn catalog_file_matches_builtin() {
    let builtin = Catalog::builtin();
    let text = builtin.to_ron();
    if std::env::var_os("BY_LIBRARY_BLESS").is_some() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/library/catalog.ron"
        );
        std::fs::write(path, &text).expect("write catalog.ron");
        return;
    }
    let parsed = Catalog::from_ron(CATALOG_RON).expect("catalog.ron parses");
    assert!(
        parsed == builtin,
        "assets/library/catalog.ron is out of date; run with BY_LIBRARY_BLESS=1"
    );
    // Serialization round-trips.
    assert_eq!(Catalog::from_ron(&text).unwrap(), builtin);
}
