use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, OpenOptions},
    path::Path,
};

use ai_van_hanh::classifier::{rule_route, Model, Sample};
use serde_json::json;

/// Trains the router on reviewed samples, evaluates it on a held-out test set
/// against the keyword-rule baseline, and writes the model to a new file.
/// Prints accuracy, abstentions, wrong-tool rate and a confusion matrix for
/// both, so the trained router is only adopted when it beats the rules (T31).
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [train_path, test_path, output] = args.as_slice() else {
        return Err("Usage: ops-train-router <train.jsonl> <test.jsonl> <new-model.json>".into());
    };
    let train = read(Path::new(train_path))?;
    let test = read(Path::new(test_path))?;
    if test.is_empty() {
        return Err("A non-empty held-out test set is required".into());
    }
    let groups: BTreeSet<_> = train.iter().map(|row| row.group_id.as_str()).collect();
    if test
        .iter()
        .any(|row| groups.contains(row.group_id.as_str()))
    {
        return Err("A group occurs in both training and test sets".into());
    }
    let model = Model::train(&train)?;
    let trained = evaluate(&test, |question| {
        model.predict(question).map(|(label, _)| label.to_owned())
    });
    let rules = evaluate(&test, |question| Some(rule_route(question).to_owned()));
    let better = trained["accuracy"].as_f64() >= rules["accuracy"].as_f64();
    let new_file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)?;
    serde_json::to_writer(new_file, &model)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "train": train.len(), "test": test.len(),
            "model": trained, "rule_baseline": rules,
            "recommendation": if better {
                "Router mới không kém router luật: có thể chạy thử qua APP_ROUTER_MODEL_PATH."
            } else {
                "Router mới kém router luật: giữ router luật (bỏ APP_ROUTER_MODEL_PATH)."
            },
        }))?
    );
    Ok(())
}

fn evaluate(test: &[Sample], predict: impl Fn(&str) -> Option<String>) -> serde_json::Value {
    let mut correct = 0usize;
    let mut abstained = 0usize;
    let mut confusion: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for row in test {
        let predicted = predict(&row.question);
        match &predicted {
            Some(label) if *label == row.route => correct += 1,
            None => abstained += 1,
            _ => {}
        }
        *confusion
            .entry(row.route.clone())
            .or_default()
            .entry(predicted.unwrap_or_else(|| "abstain".into()))
            .or_default() += 1;
    }
    let total = test.len() as f64;
    json!({
        "correct": correct,
        "abstained": abstained,
        "accuracy": correct as f64 / total,
        "wrong_tool_rate": (test.len() - correct - abstained) as f64 / total,
        "confusion": confusion,
    })
}

fn read(path: &Path) -> Result<Vec<Sample>, Box<dyn std::error::Error>> {
    let file = fs::read_to_string(path)?;
    file.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}
