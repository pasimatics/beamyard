//! Validity checks over every built-in item.

use by_library::{Catalog, Category, ItemParams, MeshData, MeshOptions, TrussShape};
use glam::Vec3;

/// Each triangle's winding normal must agree with its vertex normals.
fn inward_triangles(m: &MeshData) -> usize {
    m.indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|tri| {
            let p: Vec<Vec3> = tri
                .iter()
                .map(|&i| Vec3::from(m.positions[i as usize]))
                .collect();
            let face = (p[1] - p[0]).cross(p[2] - p[0]);
            let avg: Vec3 = tri.iter().map(|&i| Vec3::from(m.normals[i as usize])).sum();
            face.length() > 1e-10 && face.dot(avg) <= 0.0
        })
        .count()
}

#[test]
fn every_item_has_valid_geometry() {
    let catalog = Catalog::builtin();
    let mut max_tris = (0, String::new());
    for item in catalog.items() {
        for opts in [MeshOptions::low(), MeshOptions::default()] {
            let g = item.geometry(&opts);
            let m = g.merged();
            m.validate().unwrap_or_else(|e| panic!("{}: {e}", item.id));
            assert!(!m.is_empty(), "{} is empty", item.id);
            assert_eq!(inward_triangles(&m), 0, "{} has inward triangles", item.id);
            for p in &g.parts {
                assert!(!p.mesh.is_empty(), "{}: empty part", item.id);
            }
            if m.triangle_count() > max_tris.0 {
                max_tris = (m.triangle_count(), item.id.clone());
            }
        }
        let (lo, hi) = item.mesh().bounds();
        let conns = item.connectors();
        assert!(!conns.is_empty(), "{} has no connectors", item.id);
        for c in &conns {
            assert!(
                (c.direction.length() - 1.0).abs() < 1e-4,
                "{}: {}",
                item.id,
                c.name
            );
            let inside = c.position.cmpge(lo - 1e-3).all() && c.position.cmple(hi + 1e-3).all();
            // Stairs end one riser below their "top" connector (the target level).
            let exempt = matches!(item.params, ItemParams::Stairs(_)) && c.name == "top";
            assert!(
                inside || exempt,
                "{}: connector {} outside bounds",
                item.id,
                c.name
            );
        }
        let mut names: Vec<_> = conns.iter().map(|c| c.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(
            names.len(),
            conns.len(),
            "{}: duplicate connector names",
            item.id
        );
    }
    println!("largest mesh: {} triangles ({})", max_tris.0, max_tris.1);
    assert!(max_tris.0 < 60_000, "{max_tris:?}");
}

#[test]
fn straight_truss_lengths_and_end_connectors() {
    let catalog = Catalog::builtin();
    let mut count = 0;
    for item in catalog.by_category(Category::Truss) {
        let ItemParams::Truss(spec) = &item.params else {
            continue;
        };
        let TrussShape::Straight { length } = spec.shape else {
            continue;
        };
        count += 1;
        let (lo, hi) = item.mesh().bounds();
        assert!(
            lo.x.abs() < 1e-5 && (hi.x - length).abs() < 1e-4,
            "{}",
            item.id
        );
        assert!(hi.y - lo.y <= spec.width + 1e-3, "{}", item.id);
        let c = item.connectors();
        let start = c.iter().find(|c| c.name == "start").unwrap();
        let end = c.iter().find(|c| c.name == "end").unwrap();
        assert_eq!(start.position, Vec3::ZERO);
        assert_eq!(start.direction, Vec3::NEG_X);
        assert!((end.position - Vec3::X * length).length() < 1e-5);
        assert_eq!(end.direction, Vec3::X);
    }
    assert_eq!(count, 9 * by_library::TRUSS_LENGTHS_MM.len());
}

#[test]
fn catalog_lookup() {
    let catalog = Catalog::builtin();
    assert!(catalog.get("truss/f34/2000").is_some());
    assert!(catalog.get("truss/f34/cube-6way").is_some());
    assert!(catalog.get("stage/deck/2000x1000/600").is_some());
    assert!(catalog.get("nope").is_none());
    for c in Category::ALL {
        let n = catalog.by_category(c).count();
        assert_eq!(n == 0, c == Category::Fixture, "{c:?}: {n}");
    }
    let deck = catalog.get("stage/deck/1000x1000/1000").unwrap();
    let (lo, hi) = deck.mesh().bounds();
    assert_eq!(hi - lo, Vec3::new(1.0, 1.0, 1.0));
}

#[test]
fn user_catalog_parses_and_overrides() {
    let text = r#"
        (items: [
            (
                id: "truss/f34/2000",
                name: "My black 2 m truss",
                category: Truss,
                material: BlackSteel,
                params: Truss(profile: Square, width: 0.29, shape: Straight(length: 2.0)),
            ),
            (
                id: "props/my-crate",
                name: "Crate",
                category: Props,
                material: Generic,
                params: Box(size: (0.5, 0.5, 0.5)),
                tags: ["custom"],
            ),
        ])
    "#;
    let user = Catalog::from_ron(text).unwrap();
    assert_eq!(user.len(), 2);
    let mut cat = Catalog::builtin();
    let before = cat.len();
    cat.extend(user);
    assert_eq!(cat.len(), before + 1);
    assert_eq!(
        cat.get("truss/f34/2000").unwrap().name,
        "My black 2 m truss"
    );
    let dup = r#"(items: [
        (id: "a", name: "a", category: Props, material: Generic, params: Box(size: (1, 1, 1))),
        (id: "a", name: "b", category: Props, material: Generic, params: Box(size: (1, 1, 1))),
    ])"#;
    assert!(matches!(
        Catalog::from_ron(dup),
        Err(by_library::CatalogError::DuplicateId(_))
    ));
}
