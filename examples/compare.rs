use std::{env, fs, process};
use subtitle_crew::qa::report::{compare, Summary};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 {
        return Err("用法：compare 第一份報告.json 第二份報告.json".into());
    }
    let first: Summary = serde_json::from_slice(&fs::read(&args[1])?)?;
    let second: Summary = serde_json::from_slice(&fs::read(&args[2])?)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&compare(&first, &second))?
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}
