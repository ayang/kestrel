//! End-to-end checks for the example plugins shipped with Kestrel.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kestrel::platform::open::command_exists;
use kestrel::workflows::engine::{run_action_chain, run_script_filter, Effect};
use kestrel::workflows::importer::import_alfred_workflow;
use kestrel::workflows::load_manifest_from_dir;

fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples")
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kestrel-example-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn native_example_is_valid_and_filters_locally() {
    let dir = examples_dir().join("workflows/hello");
    let mut workflow = load_manifest_from_dir(&dir).unwrap();
    assert!(
        workflow.warnings.is_empty(),
        "example workflow should be valid: {:?}",
        workflow.warnings
    );
    let (trigger, rest) = workflow.match_trigger("hello ke").unwrap();
    assert_eq!(trigger.keyword, "hello");
    assert_eq!(rest, "ke");
    if !command_exists("python3") {
        return;
    }
    workflow.dir = dir;
    let outcome = run_script_filter(&workflow, "filter", "", &BTreeMap::new());
    assert!(outcome.error.is_none(), "{:?}", outcome.error);
    assert_eq!(outcome.items.len(), 5);
    let matches = kestrel::search::filter_workflow_items(&outcome.items, "kestrel");
    assert_eq!(
        matches.len(),
        1,
        "local filtering should narrow to one item"
    );
    let arg = matches[0].1.args();
    assert_eq!(arg, vec!["Hello from Kestrel!"]);
    let chain = run_action_chain(&workflow, "copy", &arg, &BTreeMap::new());
    assert!(chain.errors.is_empty(), "{:?}", chain.errors);
    assert_eq!(
        chain.effects,
        vec![Effect::Copy("Hello from Kestrel!".into())]
    );
}

#[test]
fn alfred_sample_imports_and_runs_its_script_filter() {
    let root = temp_dir("alfred");
    let archive = examples_dir().join("AlfredCompatSample.alfredworkflow");
    let report = import_alfred_workflow(&archive, &root).unwrap();
    assert_eq!(report.workflow.id, "dev.kestrel.alfred-compat-sample");
    assert!(
        report
            .workflow
            .triggers
            .iter()
            .any(|trigger| trigger.keyword == "fruit"),
        "keyword trigger should be translated"
    );
    assert_eq!(
        report
            .workflow
            .connections
            .get("FILTER")
            .cloned()
            .unwrap_or_default(),
        vec!["COPY".to_string()]
    );
    assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);

    // The generated workflow store must be reloadable by the manager.
    let workflow = report.workflow.clone();
    let manifest = load_manifest_from_dir(&report.directory).unwrap();
    assert_eq!(manifest.id, workflow.id);

    if !command_exists("python3") {
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    let outcome = run_script_filter(&workflow, "FILTER", "ap", &BTreeMap::new());
    if outcome.error.is_some() && !command_exists("sh") && !command_exists("bash") {
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    assert!(outcome.error.is_none(), "{:?}", outcome.error);
    let titles: Vec<String> = outcome.items.iter().map(|item| item.title_text()).collect();
    assert_eq!(titles, vec!["Apple", "Apricot"]);

    let chain = run_action_chain(&workflow, "COPY", &["Apple".to_string()], &BTreeMap::new());
    assert_eq!(chain.effects, vec![Effect::Copy("Apple".into())]);
    let _ = std::fs::remove_dir_all(&root);
}
