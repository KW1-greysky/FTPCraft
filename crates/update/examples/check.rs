//! `check <update.json> <update.json.minisig>`: would the app accept these?

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(manifest), Some(signature)) = (args.next(), args.next()) else {
        eprintln!("usage: check <update.json> <update.json.minisig>");
        return ExitCode::from(2);
    };
    let (Ok(manifest), Ok(signature)) = (std::fs::read(manifest), std::fs::read_to_string(signature)) else {
        eprintln!("cannot read the files");
        return ExitCode::FAILURE;
    };
    // One key at a time, to say which one signed.
    let [main_key, replacement] = ftpcraft_update::PUBLIC_KEYS;
    let mut refused = None;
    for (name, key) in [("main key", main_key), ("REPLACEMENT key", replacement)] {
        match ftpcraft_update::verify(&manifest, &signature, &[key]) {
            Ok(release) => {
                println!("accepted: version {}, signed with the {name}", release.version);
                return ExitCode::SUCCESS;
            }
            Err(e) => refused = Some(e),
        }
    }
    eprintln!("refused: {refused:?}");
    ExitCode::FAILURE
}
