use neuzot_text_extractor::*;
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let [_, path, unit] = args.as_slice() else {
        eprintln!("neuzot-extract SOCKET selection|word|sentence|paragraph");
        std::process::exit(2)
    };
    let Ok(unit) = serde_json::from_value::<Unit>(serde_json::Value::String(unit.clone())) else {
        std::process::exit(2)
    };
    match request(path.as_ref(), unit).await {
        Ok(result) => println!("{}", serde_json::to_string(&result).unwrap()),
        Err(Failure::NoTarget | Failure::Stale | Failure::Cancelled) => {}
        Err(e) => {
            eprintln!("{e:?}");
            std::process::exit(1)
        }
    }
}
