//! Drives the MCP server in-process over a duplex pipe, like a real client.

use by_core::project::Project;
use by_core::{DmxAddress, ObjectKind};
use by_mcp::backend::{Backend, FileBackend};
use by_mcp::control_client::{ControlClient, spawn_mock_app};
use by_mcp::fixtures::FixtureLibrary;
use by_mcp::{BeamyardServer, default_assets_dir};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, GetPromptRequestParams, ReadResourceRequestParams,
};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

fn fixtures() -> FixtureLibrary {
    FixtureLibrary::scan(&default_assets_dir().join("fixtures"))
}

async fn connect(backend: Backend) -> (RunningService<RoleClient, ()>, BeamyardServer) {
    let server = BeamyardServer::new(backend, by_library::Catalog::builtin(), fixtures());
    let (a, b) = tokio::io::duplex(1 << 20);
    let s = server.clone();
    tokio::spawn(async move {
        let running = s.serve(a).await.expect("server starts");
        let _ = running.waiting().await;
    });
    let client = ().serve(b).await.expect("client connects");
    (client, server)
}

async fn call(
    client: &RunningService<RoleClient, ()>,
    tool: &'static str,
    args: Value,
) -> CallToolResult {
    let args = args.as_object().cloned().unwrap_or_default();
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .unwrap_or_else(|e| panic!("{tool}: {e}"))
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn ok(client: &RunningService<RoleClient, ()>, tool: &'static str, args: Value) -> Value {
    let r = call(client, tool, args).await;
    assert_ne!(r.is_error, Some(true), "{tool} failed: {}", text(&r));
    r.structured_content.clone().unwrap_or(Value::Null)
}

fn temp_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("by-mcp-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[tokio::test]
async fn lists_tools_resources_and_prompt() {
    let (client, _) = connect(Backend::File(FileBackend::open(None, false).unwrap())).await;
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    for n in [
        "list_library",
        "describe_item",
        "list_fixture_types",
        "get_scene",
        "get_object",
        "add_item",
        "add_fixture",
        "build_stage",
        "build_truss_span",
        "build_truss_rectangle",
        "hang_fixtures",
        "auto_patch",
        "move_objects",
        "rotate_objects",
        "delete_objects",
        "rename_object",
        "group_objects",
        "undo",
        "redo",
        "validate_rig",
        "save_project",
        "new_project",
    ] {
        assert!(names.contains(&n), "missing tool {n}");
    }
    let res = client.list_resources(None).await.unwrap();
    assert_eq!(res.resources.len(), 2);
    let lib = client
        .read_resource(ReadResourceRequestParams::new("beamyard://library"))
        .await
        .unwrap();
    let body = serde_json::to_string(&lib).unwrap();
    assert!(body.contains("truss/f34/2000"));
    let prompt = client
        .get_prompt(
            GetPromptRequestParams::new("build_stage_from_description").with_arguments(
                json!({"description": "a small club stage"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert!(
        serde_json::to_string(&prompt)
            .unwrap()
            .contains("small club stage")
    );

    let lib = ok(
        &client,
        "list_library",
        json!({"category": "stage", "search": "deck"}),
    )
    .await;
    assert!(lib["total"].as_u64().unwrap() >= 6);
    let d = ok(&client, "describe_item", json!({"id": "truss/f34/3000"})).await;
    assert!((d["size"][0].as_f64().unwrap() - 3.0).abs() < 0.01);
    let ft = ok(&client, "list_fixture_types", json!({})).await;
    assert!(ft["fixture_types"].as_array().unwrap().len() >= 5);
    // Tool-level errors come back as is_error results.
    let r = call(&client, "describe_item", json!({"id": "nope"})).await;
    assert_eq!(r.is_error, Some(true));
}

/// "Build a 10×6 m stage at 1 m, front truss 10 m at 7 m height, hang 8
/// spots, patch from 1.001."
#[tokio::test]
async fn end_to_end_stage_truss_spots_patch() {
    let path = temp_path("show.byard");
    let (client, _) = connect(Backend::File(
        FileBackend::open(Some(path.clone()), false).unwrap(),
    ))
    .await;

    let stage = ok(
        &client,
        "build_stage",
        json!({"width": 10, "depth": 6, "height": 1, "stairs": ["front"]}),
    )
    .await;
    assert!(stage["group"].is_string());
    let truss = ok(
        &client,
        "build_truss_span",
        json!({"family": "f34", "start": [-5, -4, 7], "end": [5, -4, 7], "name": "Front truss"}),
    )
    .await;
    assert_eq!(truss["leftover_m"], 0.0);
    let hang = ok(
        &client,
        "hang_fixtures",
        json!({"truss": "Front truss", "fixture_type": "moving spot", "count": 8, "start_fid": 101, "patch_start": "1.001"}),
    )
    .await;
    assert_eq!(hang["fixtures"].as_array().unwrap().len(), 8);
    assert_eq!(hang["fixtures"][0]["address"], "1.001");

    let report = ok(&client, "validate_rig", json!({})).await;
    let issues = report["issues"].as_array().unwrap();
    assert!(
        issues.iter().all(|i| i["severity"] == "info"),
        "unexpected issues: {issues:?}"
    );
    let loads = report["loads"].as_array().unwrap();
    let front = loads
        .iter()
        .find(|l| l["name"] == "Front truss")
        .expect("front truss load");
    assert_eq!(front["fixtures"], 8);

    let summary = text(&call(&client, "get_scene", json!({})).await);
    assert!(summary.contains("Front truss"), "{summary}");
    ok(&client, "save_project", json!({})).await;

    // Check the saved file.
    let project = Project::load(&path).unwrap();
    let scene = &project.scene;
    let decks = scene
        .objects
        .iter()
        .filter(|o| matches!(&o.kind, ObjectKind::LibraryItem { item } if item.starts_with("stage/deck/")))
        .count();
    assert_eq!(decks, 30);
    let lib = fixtures();
    let spot = lib.find("moving spot").unwrap();
    let mode = &spot.modes[0];
    let mut fx: Vec<_> = scene.fixtures().collect();
    fx.sort_by_key(|f| match f.kind {
        ObjectKind::Fixture { fid, .. } => fid,
        _ => None,
    });
    assert_eq!(fx.len(), 8);
    for (i, f) in fx.iter().enumerate() {
        let ObjectKind::Fixture {
            address,
            fid,
            fixture_type,
            mode: m,
        } = &f.kind
        else {
            unreachable!()
        };
        assert_eq!(fixture_type, &spot.id);
        assert_eq!(m, &mode.name);
        assert_eq!(*fid, Some(101 + i as u32));
        let expected = DmxAddress::new(0, 1 + i as u16 * mode.footprint).unwrap();
        assert_eq!(*address, Some(expected));
        // Under the truss (7 m center, 0.29 m truss), spread over 10 m.
        let p = f.transform.translation;
        assert!((p.z - (7.0 - 0.145)).abs() < 1e-3, "{p}");
        assert!((p.x - (-5.0 + 0.625 + 1.25 * i as f32)).abs() < 1e-3, "{p}");
        assert!((p.y + 4.0).abs() < 1e-4);
    }
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[tokio::test]
async fn edit_tools_and_undo() {
    let (client, server) = connect(Backend::File(FileBackend::open(None, false).unwrap())).await;
    let a = ok(
        &client,
        "add_item",
        json!({"item_id": "stage/deck/2000x1000/1000", "position": [0, 0, 0], "name": "Deck A"}),
    )
    .await;
    let id = a["id"].as_str().unwrap().to_string();
    ok(&client, "add_fixture", json!({"fixture_type": "generic/generic-led-par", "position": [1, 0, 1], "orientation": "standing", "address": "2.001", "fid": 1})).await;
    ok(
        &client,
        "move_objects",
        json!({"ids": ["Deck A"], "delta": [1, 2, 0]}),
    )
    .await;
    let o = ok(&client, "get_object", json!({"id": id})).await;
    assert_eq!(o["position"], json!([1.0, 2.0, 0.0]));
    ok(
        &client,
        "rotate_objects",
        json!({"ids": [id], "rotation_deg": [0, 0, 90]}),
    )
    .await;
    let o = ok(&client, "get_object", json!({"id": id})).await;
    assert_eq!(o["rotation_deg"], json!([0.0, 0.0, 90.0]));
    ok(
        &client,
        "rename_object",
        json!({"id": id, "name": "Deck B"}),
    )
    .await;
    let g = ok(
        &client,
        "group_objects",
        json!({"ids": ["Deck B", "Generic LED Par RGBW"], "name": "Riser"}),
    )
    .await;
    assert!(g["group"].is_string());
    ok(&client, "arrange_objects", json!({"ids": ["Deck B", "Generic LED Par RGBW"], "op": "align", "axis": "y", "align_to": "min"})).await;
    let p = ok(
        &client,
        "auto_patch",
        json!({"fixtures": ["Riser"], "start": "1.010", "start_fid": 50}),
    )
    .await;
    assert_eq!(p["patch"][0]["address"], "1.010");

    // Undo patch, arrange, group, rename.
    for _ in 0..4 {
        ok(&client, "undo", json!({})).await;
    }
    let o = ok(&client, "get_object", json!({"id": id})).await;
    assert_eq!(o["name"], "Deck A");
    ok(&client, "redo", json!({})).await;
    let o = ok(&client, "get_object", json!({"id": id})).await;
    assert_eq!(o["name"], "Deck B");

    ok(&client, "delete_objects", json!({"ids": [id]})).await;
    let r = call(&client, "get_object", json!({"id": id})).await;
    assert_eq!(r.is_error, Some(true));

    let rect = ok(
        &client,
        "build_truss_rectangle",
        json!({"width": 8, "depth": 6, "height": 5, "mode": "ground_support"}),
    )
    .await;
    assert!(rect["created"].as_array().unwrap().len() > 10);
    ok(&client, "hang_fixtures", json!({"truss": "Truss rectangle back", "fixture_type": "moving wash", "spacing": 2.0, "aim": "point", "aim_point": [0, 0, 0]})).await;

    // Errors are reported, not thrown.
    let r = call(
        &client,
        "build_stage",
        json!({"width": 4, "depth": 2, "height": 0.77}),
    )
    .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("available heights"));
    let r = call(
        &client,
        "hang_fixtures",
        json!({"truss": "nothing", "fixture_type": "moving spot", "count": 2}),
    )
    .await;
    assert_eq!(r.is_error, Some(true));

    ok(&client, "new_project", json!({"name": "Fresh"})).await;
    let be = server.backend();
    let be = be.lock().await;
    let Backend::File(f) = &*be else { panic!() };
    assert!(f.project.scene.objects.is_empty());
    assert_eq!(f.project.name, "Fresh");
}

#[tokio::test]
async fn live_backend_against_mock_app() {
    let (addr, state) = spawn_mock_app("127.0.0.1:0").await.unwrap();
    let c = ControlClient::connect(&format!("ws://{addr}/control"))
        .await
        .unwrap();
    let (client, _) = connect(Backend::Live(c)).await;
    ok(
        &client,
        "build_truss_span",
        json!({"start": [0, 0, 6], "end": [6, 0, 6], "name": "Live truss"}),
    )
    .await;
    ok(&client, "hang_fixtures", json!({"truss": "Live truss", "fixture_type": "led par", "count": 4, "patch_start": "3.101"})).await;
    {
        let st = state.lock().await;
        assert_eq!(st.scene.fixtures().count(), 4);
        assert_eq!(st.revision, 2);
        let addr = st.scene.fixtures().find_map(|f| match f.kind {
            ObjectKind::Fixture { address, .. } => address,
            _ => None,
        });
        assert_eq!(addr.unwrap().universe.0, 2);
    }
    ok(&client, "undo", json!({})).await;
    assert_eq!(state.lock().await.scene.fixtures().count(), 0);
    let s = ok(&client, "save_project", json!({"path": "x.byard"})).await;
    assert_eq!(s["path"], "x.byard");
    ok(&client, "new_project", json!({})).await;
    assert!(state.lock().await.scene.objects.is_empty());
}

#[tokio::test]
async fn autosave_writes_file() {
    let path = temp_path("auto.byard");
    let (client, _) = connect(Backend::File(
        FileBackend::open(Some(path.clone()), true).unwrap(),
    ))
    .await;
    ok(
        &client,
        "add_item",
        json!({"item_id": "truss/f34/1000", "position": [0, 0, 3]}),
    )
    .await;
    assert_eq!(Project::load(&path).unwrap().scene.objects.len(), 1);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}
