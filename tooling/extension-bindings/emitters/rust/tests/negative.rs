//! Changed conformance models that planning must reject with one diagnostic.

mod support;

use runtimeconditions_binding_emitter_rust::diagnostics::Error;
use runtimeconditions_binding_emitter_rust::{model, plan, yamlio};
use serde_json::{Value, json};

fn mode_shape(properties: &mut Value) -> &mut Value {
    let item = properties
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["name"] == "mode")
        .unwrap();
    &mut item["shape"]
}

fn mutate(name: &str, model: &mut Value) {
    match name {
        "reserved-global" => {
            let declarations = model["vocabulary"]["ownedDeclarations"]
                .as_array_mut()
                .unwrap();
            let mut second = declarations[0].clone();
            second["coordinate"] = json!("kind:drop");
            second["kind"] = json!("drop");
            declarations.push(second);
        }
        "fixed-function-collision" => {
            let declarations = model["vocabulary"]["ownedDeclarations"]
                .as_array_mut()
                .unwrap();
            let mut second = declarations[0].clone();
            second["coordinate"] = json!("kind:Service");
            second["kind"] = json!("Service");
            declarations.push(second);
        }
        "enum-member-collision" => {
            let shape = mode_shape(&mut model["schemas"][0]["projection"]["properties"]);
            let upper = shape["values"][0]["value"].as_str().unwrap().to_uppercase();
            shape["values"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "value": upper }));
            let copy = shape.clone();
            *mode_shape(&mut model["scopes"][0]["projection"]["properties"]) = copy;
        }
        "unnameable-field" => {
            model["schemas"][0]["projection"]["properties"][1]["name"] = json!("💥");
        }
        other => panic!("unknown case {other}"),
    }
}

#[test]
fn negative_diagnostics() {
    let text =
        std::fs::read_to_string(support::emitter().join("testdata/negative-diagnostics.yaml"))
            .unwrap();
    let fixtures = yamlio::parse_lenient(&text).unwrap();
    let fixtures = fixtures.as_array().unwrap();
    assert_eq!(fixtures.len(), 4);
    let validator = model::model_validator().unwrap();
    for fixture in fixtures {
        let name = fixture["case"].as_str().unwrap();
        let mut model = support::load_model(&support::model_path(
            fixture["positiveCase"].as_str().unwrap(),
        ));
        mutate(name, &mut model);
        assert!(
            model::failures(&validator, &model).is_empty(),
            "{name}: the changed model must stay schema-valid"
        );
        let mut target = support::base_target();
        target.root_extension = model::root(&model).to_owned();
        let error = plan::build(&model, &target).expect_err(name);
        let Error::Diagnostic(diagnostic) = error else {
            panic!("{name}: {error}")
        };
        let actual = json!({
            "category": diagnostic.category,
            "code": diagnostic.code,
            "coordinate": diagnostic.coordinate,
            "jsonPointer": diagnostic.json_pointer,
            "message": diagnostic.message,
        });
        assert_eq!(actual, fixture["expected"], "{name}");
    }
}
