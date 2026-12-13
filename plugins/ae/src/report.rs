// How the effect reports a frame it does not draw: the failure kinds, the Warnings rows they show, and the messages After Effects displays, cut to fit.

use crate::*;
use crate::params::NAME_MAX;

// Why a render did not draw its frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    // The user or After Effects stopped the render.
    Cancel,
    // A condition the user can fix: a missing lens or pack, a rig file that does not read, a frame over the GPU memory budget, or a layer format the effect does not take.
    Skip(String),
    // An internal failure.
    Error(String),
}

impl Failure {
    // The failure of an engine call at a step: rig text the engine refuses and a frame over the GPU memory budget are the user's to fix, any other step is an error.
    pub fn engine(step: &str, message: &str) -> Failure {
        let text = format!("{step}: {message}");
        if step == "rig" || step == "rig overrides" || message.contains("GPU memory:") { Failure::Skip(text) } else { Failure::Error(text) }
    }
}

// What a SmartRender command does with its result.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    // The message to show, with whether it is shown as an error; None shows nothing.
    pub message: Option<String>,
    // The error the command returns; None returns success.
    pub error: Option<Error>,
}

// The outcome of a render: a cancel returns the cancel; a skipped frame returns success and shows its message once per instance (first is whether it has not been shown); an error returns Error::Generic with its message after the text the crate writes over the start.
pub fn outcome(result: &Result<(), Failure>, first: bool) -> Outcome {
    match result {
        Ok(()) => Outcome { message: None, error: None },
        Err(Failure::Cancel) => Outcome { message: None, error: Some(Error::InterruptCancel) },
        Err(Failure::Skip(m)) => Outcome { message: first.then(|| fit_message(&format!("Lensed: {m}"))), error: None },
        Err(Failure::Error(m)) => Outcome { message: Some(error_message(Error::Generic, m)), error: Some(Error::Generic) },
    }
}

// The bytes of return_msg in PF_OutData, the terminating zero included.
pub const RETURN_MSG_BYTES: usize = 256;

// The longest start of a text that fits in max bytes and ends on a character boundary.
pub fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

// A message as return_msg holds it: no zero inside, cut to leave room for the terminating zero.
pub fn fit_message(text: &str) -> String {
    let clean = text.replace('\0', "");
    cut(&clean, RETURN_MSG_BYTES - 1).to_string()
}

// The text the after-effects crate's EffectMain writes, without a terminating zero, over the start of return_msg when a command returns an error other than a cancel (define_effect! in plugin_base.rs).
pub fn crate_error_text(e: Error) -> String {
    format!("EffectMain returned error: {e:?}")
}

// The message of an error returned to After Effects: it starts with the crate's text, so the bytes the crate writes over it are the same, and the dialog reads our text whole after it.
pub fn error_message(e: Error, text: &str) -> String {
    fit_message(&format!("{}. Lensed: {text}", crate_error_text(e)))
}

// Writes a message into return_msg with its terminating zero; an error is shown as an error dialog.
// set_return_msg of the crate asserts the length and copies no terminating zero, so the text is cut first and the zero written with it.
pub fn set_message(out_data: &mut OutData, text: &str, error: bool) {
    let mut bytes = fit_message(text);
    bytes.push('\0');
    if error {
        out_data.set_error_msg(&bytes);
    } else {
        out_data.set_return_msg(&bytes);
    }
}

// Whether a message has not been shown for an instance in this process; it counts as shown from now on.
pub fn first_time(id: u64, message: &str) -> bool {
    static SHOWN: OnceLock<Mutex<HashSet<(u64, String)>>> = OnceLock::new();
    SHOWN.get_or_init(|| Mutex::new(HashSet::new())).lock().map(|mut set| set.insert((id, message.to_string()))).unwrap_or(false)
}

// A text cut to a parameter name.
pub fn row(text: &str) -> String {
    cut(text, NAME_MAX).to_string()
}

// A file name without its folder, a user reference's prefix, and its .json extension.
pub fn stem(rig: &str) -> String {
    let name = rig.rsplit(['/', '\\']).next().unwrap_or(rig);
    let name = name.strip_prefix("user:").unwrap_or(name);
    name.strip_suffix(".json").unwrap_or(name).to_string()
}

// The pack of the message of docs/PACKS.md for a reference whose pack is not installed.
pub fn missing_pack(message: &str) -> Option<&str> {
    message.strip_prefix("lens pack ")?.split_once(" is not installed (lens ").map(|(id, _)| id)
}

// The Warnings row of a pack that is not installed: Missing pack: <id>, or No pack: <id> when that is too long for a name.
pub fn pack_row(id: &str) -> String {
    let long = format!("Missing pack: {id}");
    if long.len() <= NAME_MAX { long } else { row(&format!("No pack: {id}")) }
}

// The Warnings rows of a rig state whose lens is missing: the pack that is not installed, then the lens; none when the rig file is there.
// resolved is the rig file's path or the message of a reference that does not resolve, and exists tells whether a path is a file.
pub fn missing_lens_rows(rig: &str, resolved: &Result<String, String>, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let lens = row(&format!("Missing lens: {}", stem(if rig.is_empty() { DEFAULT_RIG } else { rig })));
    match resolved {
        Ok(path) if exists(path) => Vec::new(),
        Ok(_) => vec![lens],
        Err(message) => match missing_pack(message) {
            Some(id) => vec![pack_row(id), lens],
            None => vec![lens],
        },
    }
}

// The Warnings row of a frame the effect did not draw (Failure::Skip).
pub fn skip_row(message: &str) -> String {
    if let Some(id) = missing_pack(message) {
        return pack_row(id);
    }
    if let Some(path) = message.strip_prefix("cannot read the rig file ") {
        return row(&format!("Unreadable rig: {}", stem(path)));
    }
    if message.contains("GPU memory:") {
        return "Over GPU memory budget".to_string();
    }
    if message.starts_with("rig overrides: ") {
        return "Overrides do not read".to_string();
    }
    if message.starts_with("rig: ") {
        return "Rig does not read".to_string();
    }
    if message.starts_with("the depth layer's pixel format") {
        return "Depth layer format".to_string();
    }
    if message.starts_with("the layer's pixel format") {
        return "Layer format".to_string();
    }
    row(&format!("Not drawn: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACK: &str = "lens pack lensed-test.fixture is not installed (lens tessar-1902.50mm.json). Install it, or add its folder to LENSED_LENS_PATH.";

    #[test]
    fn the_crate_overwrites_the_start_of_a_message_with_its_own_text() {
        // The bytes After Effects showed: the crate's text over the start of ours, with no terminating zero after it.
        let ours = format!("Lensed: {PACK}");
        let wrapper = crate_error_text(Error::Generic);
        assert_eq!(wrapper, "EffectMain returned error: Generic");
        let mut buffer = [0u8; RETURN_MSG_BYTES];
        buffer[..ours.len()].copy_from_slice(ours.as_bytes());
        buffer[..wrapper.len()].copy_from_slice(wrapper.as_bytes());
        let shown = std::ffi::CStr::from_bytes_until_nul(&buffer).unwrap().to_str().unwrap();
        assert!(shown.starts_with("EffectMain returned error: Genericure is not installed (lens tessar-1902.50mm.json)."), "{shown}");
        // An error message starts with the same text, so the bytes written over it change nothing.
        let message = error_message(Error::Generic, "engine: no GPU adapter");
        let mut buffer = [0u8; RETURN_MSG_BYTES];
        buffer[..message.len()].copy_from_slice(message.as_bytes());
        buffer[..wrapper.len()].copy_from_slice(wrapper.as_bytes());
        let shown = std::ffi::CStr::from_bytes_until_nul(&buffer).unwrap().to_str().unwrap();
        assert_eq!(shown, "EffectMain returned error: Generic. Lensed: engine: no GPU adapter");
    }

    #[test]
    fn a_long_message_is_cut_on_a_character_boundary() {
        let path = format!("rigs/{}/lens.json", "\u{00e9}tude/".repeat(60));
        let message = fit_message(&format!("Lensed: cannot read the rig file {path}"));
        assert!(message.len() < RETURN_MSG_BYTES, "{}", message.len());
        assert!(message.starts_with("Lensed: cannot read the rig file rigs/"));
        assert!(path.len() > RETURN_MSG_BYTES);
        let error = error_message(Error::Generic, &format!("cannot read the rig file {path}"));
        assert!(error.len() < RETURN_MSG_BYTES && error.starts_with(&crate_error_text(Error::Generic)));
        assert_eq!(cut("ab\u{00e9}", 3), "ab");
        assert_eq!(cut("ab\u{00e9}", 4), "ab\u{00e9}");
        assert_eq!(fit_message("a\0b"), "ab");
    }

    #[test]
    fn a_render_that_cannot_draw_passes_and_tells_once() {
        let skip: Result<(), Failure> = Err(Failure::Skip(PACK.to_string()));
        let first = outcome(&skip, true);
        assert_eq!(first.error, None);
        assert_eq!(first.message.as_deref(), Some(format!("Lensed: {PACK}").as_str()));
        assert_eq!(outcome(&skip, false), Outcome { message: None, error: None });
        assert_eq!(outcome(&Err(Failure::Cancel), true), Outcome { message: None, error: Some(Error::InterruptCancel) });
        let error = outcome(&Err(Failure::Error("render: device lost".to_string())), false);
        assert_eq!(error.error, Some(Error::Generic));
        assert_eq!(error.message.as_deref(), Some("EffectMain returned error: Generic. Lensed: render: device lost"));
        assert_eq!(outcome(&Ok(()), true), Outcome { message: None, error: None });
        assert!(first_time(7, "a"));
        assert!(!first_time(7, "a"));
        assert!(first_time(8, "a"));
        assert!(first_time(7, "b"));
    }

    #[test]
    fn engine_failures_the_user_can_fix_are_skips() {
        assert!(matches!(Failure::engine("rig", "expected value at line 1"), Failure::Skip(_)));
        assert!(matches!(Failure::engine("render", "GPU memory: this frame needs 9.00 GB at least, over the budget of 6.00 GB"), Failure::Skip(_)));
        assert_eq!(Failure::engine("render", "device lost"), Failure::Error("render: device lost".to_string()));
    }

    #[test]
    fn a_missing_lens_names_its_pack_and_lens() {
        let rig = "pack:lensed-test.fixture/tessar-1902.50mm.json";
        let rows = missing_lens_rows(rig, &Err(PACK.to_string()), |_| false);
        assert_eq!(rows, vec!["No pack: lensed-test.fixture", "Missing lens: tessar-1902.50mm"]);
        assert_eq!(pack_row("example.anamorph"), "Missing pack: example.anamorph");
        let long = pack_row("a.very.long.pack.identifier.name");
        assert!(long.starts_with("No pack: a.very.long") && long.len() == NAME_MAX, "{long}");
        let gone = missing_lens_rows("user:gone.35mm.json", &Err("lens user:gone.35mm.json is not in the lens library".to_string()), |_| false);
        assert_eq!(gone, vec!["Missing lens: gone.35mm"]);
        assert_eq!(missing_lens_rows("removed/x.25mm.json", &Ok("/library/gone/x.25mm.json".to_string()), |_| false), vec!["Missing lens: x.25mm"]);
        assert!(missing_lens_rows("dgauss.50mm.json", &Ok("/library/dgauss.50mm.json".to_string()), |_| true).is_empty());
        for r in rows.iter().chain(gone.iter()) {
            assert!(r.len() <= NAME_MAX, "{r}");
        }
    }

    #[test]
    fn a_skipped_frame_has_a_short_row() {
        assert_eq!(skip_row(PACK), "No pack: lensed-test.fixture");
        assert_eq!(skip_row("cannot read the rig file D:/rigs/some.35mm.json"), "Unreadable rig: some.35mm");
        assert_eq!(skip_row("render: GPU memory: this frame needs 9.00 GB at least"), "Over GPU memory budget");
        assert_eq!(skip_row("rig: expected value at line 1"), "Rig does not read");
        assert_eq!(skip_row("the depth layer's pixel format is not 8, 16, or 32 bit"), "Depth layer format");
        let long = skip_row(&format!("cannot read the rig file D:/{}.json", "x".repeat(300)));
        assert!(long.len() <= NAME_MAX && long.starts_with("Unreadable rig: "));
    }
}
