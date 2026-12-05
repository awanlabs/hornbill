//! Print the OpenAPI document to stdout. Used by `open-api/bin/generate.sh`.

fn main() -> Result<(), serde_json::Error> {
    let spec = hornbill_server::openapi().to_pretty_json()?;
    println!("{spec}");
    Ok(())
}
