//! What `vocalink` tells `vocalink-window`: one JSON object per line. The window
//! says `{"ready":true}` once it can show pages, and answers a dialog with
//! `{"chosen": [paths]}`, or `{"chosen": null}` when it was cancelled.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Order {
    Load {
        url: String,
    },
    Show,
    /// Close as if the user had asked to: the page saves first.
    Close,
    /// The program is ending: close, and remember the size.
    Quit,
    Open {
        extensions: Vec<String>,
    },
    Save {
        name: String,
        extension: String,
    },
}
