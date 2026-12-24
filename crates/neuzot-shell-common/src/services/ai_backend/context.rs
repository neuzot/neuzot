/// A preflight estimate, not measured token usage. Allow room for CLI instructions
/// and output. Never slice the current request or a selected file to fit it.
pub fn fits_input(text: &str, limit: Option<usize>) -> bool {
    fits_bytes(text.len(), limit)
}

fn fits_bytes(bytes: usize, limit: Option<usize>) -> bool {
    match limit {
        None => bytes <= 2 * 1024 * 1024,
        Some(n) => bytes.div_ceil(2) <= n.saturating_sub((n / 8).min(16_384)),
    }
}
