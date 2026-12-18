//! The Files Not Added list: what the scans saw but didn't add, with why.

use lune_core::LeftOutReason;

pub fn reason(reason: &LeftOutReason) -> String {
    match reason {
        LeftOutReason::Tags(cause) => format!("Tags couldn't be read: {cause}"),
        LeftOutReason::Link => "Linked file; links aren't followed".to_owned(),
        LeftOutReason::NonUtf8Name => "Name isn't valid UTF-8".to_owned(),
        LeftOutReason::Unreadable(cause) => format!("Couldn't be opened: {cause}"),
        LeftOutReason::UnsupportedCodec(codec) => {
            format!("Can't be played: {codec} isn't supported")
        }
    }
}

#[cfg(test)]
#[path = "../tests/state/left_out_test.rs"]
mod tests;
