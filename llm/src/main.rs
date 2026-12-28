//! STUB: the command engine work package replaces this file.
#[path = "../../src/sandbox.rs"]
mod sandbox;

fn main() -> anyhow::Result<()> {
    sandbox::cut_network()?;
    sandbox::prove_no_network()?;
    println!("blocked");
    Ok(())
}
