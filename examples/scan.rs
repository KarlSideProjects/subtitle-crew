use std::{env, fs, path::Path, sync::atomic::AtomicBool};
use subtitle_crew::{
    engine::{self, TranslationConfig},
    glossary,
    model::Project,
    srt,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = env::args().collect();
    if !(3..=4).contains(&a.len()) {
        return Err("scan INPUT.srt NEW_DIR [series.json]".into());
    }
    let dir = Path::new(&a[2]);
    fs::create_dir_all(dir)?;
    let cues = srt::parse(&fs::read_to_string(&a[1])?)?;
    let terms = if a.len() == 4 {
        serde_json::from_slice(&fs::read(&a[3])?)?
    } else {
        vec![]
    };
    glossary::validate(&terms)?;
    let endpoint = env::var("SUBTRANS_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8080/v1/chat/completions".into());
    let model = subtitle_crew::film::configured_model(&endpoint)?;
    let path = dir.join("scan.json");
    let mut p = if path.exists() {
        engine::load(&path)?
    } else {
        Project {
            cues: cues.clone(),
            ..Default::default()
        }
    };
    if p.cues.len() != cues.len()
        || p.cues.iter().zip(&cues).any(|(x, y)| {
            x.id != y.id
                || x.original != y.original
                || x.start_ms != y.start_ms
                || x.end_ms != y.end_ms
        })
        || (!p.settings.model.is_empty() && p.settings.model != model)
    {
        return Err("Scan input changed".into());
    }
    p.settings.model = model.clone();
    let config = TranslationConfig {
        model,
        endpoint,
        key: String::new(),
        terms: terms.clone(),
        characters: vec![],
        summary: String::new(),
        instructions: String::new(),
        max_batch_chars: 4000,
        max_output_tokens: 4096,
        review_endpoint: String::new(),
        review_key: String::new(),
        review_model: String::new(),
        manual_review: Default::default(),
        limits: Default::default(),
    };
    let mut book = p.glossary.clone();
    glossary::scan(&cues, &mut book, &config, &AtomicBool::new(false), |b| {
        eprintln!("Scanned {}/{}", b.scanned, cues.len());
        p.glossary = b.clone();
        engine::save(&path, &p)
    })?;
    p.settings.advanced.terms = glossary::assemble(&mut book, &cues, &terms)?;
    p.glossary = book;
    engine::save(&path, &p)?;
    Ok(())
}
