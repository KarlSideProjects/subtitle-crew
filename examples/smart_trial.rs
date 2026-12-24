use std::{env, fs::OpenOptions, io::Write, sync::atomic::AtomicBool, time::Instant};
use subtitle_crew::{
    engine::{self, TranslationConfig},
    smart,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    if args.len() != 6 {
        return Err("smart_trial PROJECT.json NEW_OUTPUT.json COUNT MODEL CONCURRENCY".into());
    }
    let count: usize = args[3].parse()?;
    let concurrency: usize = args[5].parse()?;
    if count == 0 {
        return Err("COUNT must be positive".into());
    }
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[2])?;
    let project = engine::load(std::path::Path::new(&args[1]))?;
    let advanced = project.settings.advanced.clone();
    let config = TranslationConfig {
        endpoint: "http://127.0.0.1:8080/v1/chat/completions".into(),
        model: args[4].clone(),
        key: String::new(),
        terms: advanced.terms.clone(),
        characters: advanced.characters.clone(),
        summary: String::new(),
        instructions: String::new(),
        max_batch_chars: advanced.max_batch_chars.max(1),
        max_output_tokens: advanced.max_output_tokens.max(1),
        review_endpoint: String::new(),
        review_model: String::new(),
        review_key: String::new(),
        manual_review: Default::default(),
        limits: advanced,
    };
    let cues = &project.cues[..count.min(project.cues.len())];
    let start = Instant::now();
    let result =
        smart::review_parallel(cues, &config, &AtomicBool::new(false), concurrency, |p| {
            eprintln!("完成 {} / {}，失敗 {}", p.completed, p.total, p.failed)
        })?;
    serde_json::to_writer_pretty(
        &mut output,
        &serde_json::json!({"elapsed_seconds":start.elapsed().as_secs_f64(),"model":args[4],"concurrency":concurrency,"cues":cues,"outcome":result}),
    )?;
    output.write_all(b"\n")?;
    if result.counts.failed > 0 {
        return Err("智慧審校有失敗項目".into());
    }
    Ok(())
}
