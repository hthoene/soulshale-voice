//! What the page with the settings shows.

use crate::panel::{Field, Page, Section};

pub(crate) const PAGE: Page = Page {
    title: "Voice chat",
    help: "Players with a voice chat mod talk to those near them.",
    sections: &[
        Section {
            id: "talking",
            title: "Talking",
            fields: &[
                Field {
                    unit: "blocks",
                    ..Field::new("max-distance", "How far players are heard")
                },
                Field {
                    unit: "blocks",
                    ..Field::new("whisper-distance", "How far whispering is heard")
                },
                Field::new("groups", "Groups"),
                Field::new("spectator-interaction", "Spectators are heard"),
                Field {
                    mark: "careful",
                    ..Field::new("allow-recording", "Players may record")
                },
                Field::new("plasmo", "Plasmo Voice"),
            ],
        },
        Section {
            id: "sound",
            title: "Sound and connection",
            fields: &[
                Field::new("codec", "Sound mode"),
                Field {
                    unit: "bytes",
                    mark: "careful",
                    ..Field::new("mtu", "Largest voice packet")
                },
                Field {
                    unit: "milliseconds",
                    mark: "careful",
                    ..Field::new("keep-alive", "Time between keep-alives")
                },
            ],
        },
        Section {
            id: "network",
            title: "Network",
            fields: &[
                Field {
                    mark: "locked",
                    ..Field::new("port", "UDP port")
                },
                Field {
                    mark: "private",
                    ..Field::new("bind-address", "Address of the voice chat")
                },
                Field {
                    mark: "private",
                    ..Field::new("host", "Address for the players")
                },
            ],
        },
        Section {
            id: "chat",
            title: "Messages in the chat",
            fields: &[
                Field::new("chat.name", "Name in front"),
                Field::new("chat.accent", "Colour of the name"),
                Field::new("chat.marks", "Colour of the marks"),
                Field::new("chat.text", "Colour of the text"),
                Field::new("chat.values", "Colour of the values"),
                Field::new("chat.errors", "Colour of mistakes"),
            ],
        },
    ],
};
