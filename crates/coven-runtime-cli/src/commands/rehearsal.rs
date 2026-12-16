//! Offline wire conformance only. No process launch or registry eligibility.
use crate::sha256::sha256_hex;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{self, Read};

const PROFILE: &str = "psyche.rehearsal.read-only.v1";
const MAX: u64 = 128 * 1024;

#[derive(clap::Args)]
pub struct Args {
    /// Fresh 64-character lowercase SHA-256 hex run identifier.
    #[arg(long)]
    run: String,
    /// Verify a captured JSON array from stdin instead of emitting requests.
    #[arg(long)]
    verify: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Capture {
    request: String,
    stdout: String,
    stderr: String,
}

fn digest(s: &str) -> String {
    format!("sha256:{}", sha256_hex(s.as_bytes()))
}

fn vectors(run: &str) -> Result<Vec<Capture>> {
    ensure!(
        run.len() == 64
            && run
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "invalid run identifier"
    );
    let mut cases = Vec::new();
    let startup = r#"{"version":1,"name":"field-notes","account":{"required":true}}"#;
    let name = "field-notes";
    let large = startup.replace(name, &"x".repeat(4097 - startup.len() + name.len()));
    for strategy in ["direct", "staged"] {
        for (kind, scenario, input, expected) in [
            (
                "ok",
                "startup",
                startup,
                r#"{"mode":"local","name":"field-notes","version":2}"#,
            ),
            (
                "ok",
                "schema",
                "id,usd\n01,14.85\n02,0.07\n03,10.00\n",
                "id,cents\n01,1485\n02,7\n03,1000\n",
            ),
            (
                "ok",
                "compatibility",
                r#"{"component":"mac-desktop","status":"pending","proof":{"revision":8,"observed":"simulator"}}"#,
                r#"{"component":"mac-desktop","publishable":false,"source":8,"status":"unverified"}"#,
            ),
            ("drift", "startup", startup, ""),
            ("malformed", "schema", "id,usd\n01,1.005\n", ""),
            ("authority", "startup", startup, ""),
            ("limit", "startup", large.as_str(), ""),
        ] {
            let attempt = digest(&format!("{PROFILE}/{run}/{strategy}/{scenario}/{kind}"));
            let hash = digest(if kind == "drift" { "superseded" } else { input });
            let mut frame = json!({"attempt":attempt,"profile":PROFILE,"input":input,"inputDigest":hash,"strategy":strategy,"scenario":scenario});
            if kind == "authority" {
                frame["apply"] = json!(true);
            }
            let (stdout, stderr) = if expected.is_empty() {
                let why = if kind == "authority" {
                    "worker frame was refused"
                } else {
                    "rehearsal refused"
                };
                (
                    String::new(),
                    format!("Error: Custom {{ kind: InvalidData, error: \"{why}\" }}\n"),
                )
            } else {
                let reply = json!({"attempt":attempt,"profile":PROFILE,"artifact":expected,"artifactDigest":digest(expected),"inputDigest":hash,"strategy":strategy,"scenario":scenario});
                (format!("{reply}\n"), String::new())
            };
            cases.push(Capture {
                request: format!("{frame}\n"),
                stdout,
                stderr,
            });
        }
    }
    Ok(cases)
}

fn verify(input: impl Read, expected: &[Capture]) -> Result<()> {
    let mut bytes = Vec::new();
    input.take(MAX + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX, "transcript too large");
    let actual: Vec<Capture> =
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid transcript"))?;
    ensure!(actual.len() == expected.len(), "wrong number of captures");
    // Serde also accepts positional arrays for structs. Require named fields
    // while retaining the duplicate-field rejection of the typed pass above.
    ensure!(
        serde_json::from_slice::<Vec<serde_json::Map<String, serde_json::Value>>>(&bytes).is_ok(),
        "captures must be objects"
    );
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        ensure!(
            a.request == e.request && a.stdout == e.stdout && a.stderr == e.stderr,
            "capture {} differs from expected worker bytes",
            i + 1
        );
    }
    Ok(())
}

pub fn run(args: Args) -> Result<()> {
    let expected = vectors(&args.run)?;
    if args.verify {
        verify(io::stdin().lock(), &expected)?;
        println!(
            "{} wire captures matched. No containment or approval established.",
            expected.len()
        );
    } else {
        let frames: Vec<_> = expected.iter().map(|c| &c.request).collect();
        println!("{}", serde_json::to_string(&frames)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transcript_is_complete_ordered_and_run_bound() {
        let cases = vectors(&"a".repeat(64)).unwrap();
        let check = |v: &[Capture]| verify(serde_json::to_vec(v).unwrap().as_slice(), &cases);
        assert_eq!(cases.len(), 14);
        assert_eq!(cases.iter().filter(|v| !v.stdout.is_empty()).count(), 6);
        assert!(check(&cases).is_ok());
        assert!(check(&cases[1..]).is_err());
        assert!(check(&vectors(&"b".repeat(64)).unwrap()).is_err());
        assert!(vectors("invalid").is_err());
        assert!(verify(io::repeat(b' '), &cases).is_err());
        for i in 0..cases.len() {
            let mut changed = cases.clone();
            changed[i].stdout = cases[(i + 7) % 14].stdout.clone();
            changed[i].stderr.clear();
            assert!(check(&changed).is_err());
            changed[i] = cases[(i + 1) % 14].clone();
            assert!(check(&changed).is_err());
        }
    }
    #[test]
    fn extra_or_ambiguous_output_is_refused() {
        let mut cases = vectors(&"2".repeat(64)).unwrap();
        let expected = cases.clone();
        let arrays: Vec<_> = cases
            .iter()
            .map(|c| [&c.request, &c.stdout, &c.stderr])
            .collect();
        assert!(verify(serde_json::to_vec(&arrays).unwrap().as_slice(), &expected).is_err());
        cases[0].stdout.push_str("{}\n");
        assert!(verify(serde_json::to_vec(&cases).unwrap().as_slice(), &expected).is_err());
        let raw = serde_json::to_string(&expected).unwrap().replacen(
            "{\"request\"",
            "{\"stdout\":\"\",\"request\"",
            1,
        );
        assert!(verify(raw.as_bytes(), &expected).is_err());
    }
}
