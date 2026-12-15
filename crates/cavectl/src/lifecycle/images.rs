//! Image cleanup is an optional, best-effort step after archiving a Pod.
//! Refuse custom images, retagged images and any unverified reference.
use super::*;

fn distributed(image: &str, id: &str) -> bool {
    // Pairs come from the OCI config digests pinned by the Windows releases.
    // A familiar tag alone is insufficient authority to delete a local image.
    const KNOWN: &[(&str, &str)] = &[
        (
            "localhost/caveman-stack:v2.0.0-alpha.1",
            "f71ba9e5b4122fc0d32fc489dc4488fbd4bd5a5ec602159fb4093fb194b86a15",
        ),
        (
            "localhost/caveman-stack:v2.0.0-alpha.2",
            "ca4487975325c7f59dea2326351ddefd98468dde9095ad1bc10e518077319954",
        ),
        (
            "localhost/caveman-stack:v2.0.0-alpha.3",
            "483bcb62bd3e4feae766ba2df0de773bc0427e07ad060fa6f1daac5cb62382dc",
        ),
        (
            "localhost/caveman-stack:v2-pod-check",
            "f02d12e7f8d9676871e982f526b59be6f8b6561cba0fc16bc3de165cddc5f563",
        ),
        (
            "localhost/caveman-stack:v2.0.0-alpha.4",
            "0b4cf6247c961f7ffec11f233162d206233000244bf7eb6385dfb78667b349c0",
        ),
        (
            "localhost/caveman-stack:v2.0.0-personal.1",
            "db34b776e7e0cb0fa9fa446f46d41d41ff276a64234c200285685af0d3318f1f",
        ),
        (
            "localhost/caveman-stack:v2.0.0-alpha.6",
            "b4cdc90f88ad830d8e284871e6e5aa506e6756c141a5f64ff433a83e8ed4b4fb",
        ),
    ];
    KNOWN.contains(&(image, id))
}

fn image_exists(id: &str) -> Result<bool> {
    match tool("podman")
        .args(["image", "exists", id])
        .output()?
        .status
        .code()
    {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("cannot verify image availability"),
    }
}

fn referenced(id: &str) -> Result<bool> {
    // Include stopped containers and containers launched outside Caveman.
    let result = checked(tool("podman").args([
        "ps",
        "--all",
        "--quiet",
        "--filter",
        &format!("ancestor={id}"),
    ]))?;
    Ok(!result.is_empty())
}

fn attempt(paths: &Layout, pod: &Instance) -> Result<&'static str> {
    let id = pod
        .image_id
        .strip_prefix("sha256:")
        .filter(|d| hex_digest(d))
        .context("missing image ID")?;
    if !distributed(&pod.image, id) {
        return Ok("custom");
    }
    // A stopped Pod can have no Podman container at all. Check its saved
    // registration before asking Podman about every other consumer.
    if paths
        .all()?
        .iter()
        .any(|p| p.image_id == pod.image_id || p.image == pod.image)
    {
        return Ok("shared_pod");
    }
    if !image_exists(id)? {
        return Ok("absent");
    }
    let meta = checked(tool("podman").args([
        "image",
        "inspect",
        "--format",
        r#"{{.Id}} {{json .RepoTags}}"#,
        id,
    ]))?;
    let (found, tags) = meta.split_once(' ').context("missing image metadata")?;
    ensure!(
        found.strip_prefix("sha256:").unwrap_or(found) == id,
        "image ID mismatch"
    );
    let names: Vec<String> = serde_json::from_str(tags)?;
    if names.len() != 1 || names[0] != pod.image {
        return Ok("other_tags");
    }
    if referenced(id)? {
        return Ok("shared_container");
    }
    // Never use a tag, a short ID, --force or a store-wide prune. A consumer
    // appearing after the checks makes Podman refuse the non-forced removal.
    let result = tool("podman")
        .args(["image", "rm", "--no-prune", id])
        .output()?;
    if !image_exists(id)? {
        return Ok(if result.status.success() {
            "removed"
        } else {
            "absent"
        });
    }
    if referenced(id)? {
        return Ok("shared_container");
    }
    Ok("failed")
}

pub(super) fn cleanup(paths: &Layout, pod: &Instance, requested: bool) -> &'static str {
    if !requested {
        return "kept";
    }
    attempt(paths, pod).unwrap_or("unverified")
}
