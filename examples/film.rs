use subtitle_crew::film;
fn main() {
    let name = std::env::args().nth(1).unwrap_or_default();
    let model = film::local_model().ok();
    let query = model
        .as_deref()
        .map_or_else(|| film::parse(&name), |m| film::identify(&name, m));
    let results = film::search(&query).unwrap_or_default();
    let mut matched = film::confident(&query, &results);
    if let (Some(film), Some(model)) = (matched.as_mut(), model.as_deref()) {
        film::enrich(film, model);
    }
    println!(
        "{}",
        serde_json::json!({"model":model,"query":query,"results":results,"matched":matched})
    );
}
