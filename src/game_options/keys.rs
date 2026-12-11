// LWJGL 2 keyboard codes, in scan-code order. Newer clients store GLFW key names.
const ROWS: &[(i32, &str)] = &[
    (
        0,
        "unknown escape 1 2 3 4 5 6 7 8 9 0 minus equal backspace tab",
    ),
    (
        16,
        "q w e r t y u i o p left.bracket right.bracket enter left.control",
    ),
    (
        30,
        "a s d f g h j k l semicolon apostrophe grave.accent left.shift backslash",
    ),
    (
        44,
        "z x c v b n m comma period slash right.shift keypad.multiply left.alt space caps.lock",
    ),
    (59, "f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 num.lock scroll.lock"),
    (
        71,
        "keypad.7 keypad.8 keypad.9 keypad.subtract keypad.4 keypad.5 keypad.6 keypad.add keypad.1 keypad.2 keypad.3 keypad.0 keypad.decimal",
    ),
    (87, "f11 f12"),
    (100, "f13 f14 f15 f16 f17 f18"),
    (113, "f19"),
    (141, "keypad.equal"),
    (156, "keypad.enter right.control"),
    (181, "keypad.divide"),
    (183, "print.screen right.alt"),
    (197, "pause"),
    (199, "home up page.up"),
    (203, "left"),
    (205, "right"),
    (207, "end down page.down insert delete"),
    (219, "left.win right.win menu"),
];

fn keyboard() -> impl Iterator<Item = (i32, &'static str)> {
    ROWS.iter()
        .flat_map(|(start, row)| (*start..).zip(row.split_ascii_whitespace()))
}

// Only used for comparison when Minecraft hasn't written this binding yet.
// An unfamiliar action has no assumed default and never erases an existing edit.
pub(super) fn default_binding(option: &str, field: &str, release_time: &str) -> Option<String> {
    let name = match field.strip_prefix("key.")? {
        "attack" => return Some("key.mouse.left".into()),
        "use" => return Some("key.mouse.right".into()),
        "pickItem" => return Some("key.mouse.middle".into()),
        "forward" => "w",
        "back" => "s",
        "left" => "a",
        "right" => "d",
        "jump" => "space",
        "sneak" => "left.shift",
        "sprint" => "left.control",
        "drop" => "q",
        "inventory" if option == "key_Build" => "b",
        // Beta 1.4 switched I to E without renaming key_key.inventory.
        "inventory" if release_time < "2011-03-30" => "i",
        "inventory" => "e",
        "chat" => "t",
        "playerlist" => "tab",
        "command" => "slash",
        "socialInteractions" => "p",
        "screenshot" => "f2",
        "togglePerspective" => "f5",
        "fullscreen" => "f11",
        "smoothCamera" | "spectatorOutlines" | "streamCommercial" | "streamToggleMic" => "unknown",
        "streamStartStop" => "f7",
        "streamPauseUnpause" => "f8",
        "swapOffhand" | "fog" => "f",
        "saveToolbarActivator" => "c",
        "loadToolbarActivator" => "x",
        "advancements" => "l",
        "saveLocation" => "enter",
        "loadLocation" => "r",
        action => {
            let slot = action.strip_prefix("hotbar.")?;
            if !matches!(slot.as_bytes(), [b'1'..=b'9']) {
                return None;
            }
            slot
        }
    };
    Some(format!("key.keyboard.{name}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Keys {
    KeyboardOnly, // Classic, Alpha and early Beta index LWJGL's keyboard array directly.
    Numeric,
    ShortNames, // Early LWJGL 3 snapshots used key.w instead of key.keyboard.w.
    Names,
}

impl Keys {
    pub(super) fn decode(self, value: &str) -> Option<String> {
        if matches!(self, Self::KeyboardOnly | Self::Numeric) {
            let code: i32 = value.parse().ok()?;
            if self == Self::KeyboardOnly && u8::try_from(code).is_err() {
                return None;
            }
            let name = match code {
                -100 => "key.mouse.left".into(),
                -99 => "key.mouse.right".into(),
                -98 => "key.mouse.middle".into(),
                -97..=-1 => format!("key.mouse.{}", code + 101),
                _ => keyboard().find(|(n, _)| *n == code).map_or_else(
                    || code.to_string(), // No GLFW equivalent; still portable between old clients.
                    |(_, name)| format!("key.keyboard.{name}"),
                ),
            };
            return Some(name);
        }
        if value.is_empty()
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return None;
        }
        if value.starts_with("key.mouse.")
            || value.starts_with("scancode.")
            || value.starts_with("key.keyboard.")
        {
            return Some(value.into());
        }
        if self == Self::ShortNames {
            return value
                .strip_prefix("key.")
                .map(|s| format!("key.keyboard.{s}"));
        }
        None
    }

    pub(super) fn encode(self, value: &str) -> Option<String> {
        let name = value.strip_prefix("key.keyboard.");
        match self {
            Self::KeyboardOnly | Self::Numeric => {
                let code = if let Some(name) = name {
                    keyboard().find(|(_, key)| *key == name)?.0
                } else if let Some(button) = value.strip_prefix("key.mouse.") {
                    match button {
                        "left" => -100,
                        "right" => -99,
                        "middle" => -98,
                        _ => {
                            button
                                .parse::<i32>()
                                .ok()
                                .filter(|n| (4..=100).contains(n))?
                                - 101
                        }
                    }
                } else {
                    value.parse().ok()?
                };
                if self == Self::KeyboardOnly && u8::try_from(code).is_err() {
                    return None;
                }
                Some(code.to_string())
            }
            Self::ShortNames => {
                let value = Self::Names.decode(value)?;
                Some(match value.strip_prefix("key.keyboard.") {
                    Some(name) => format!("key.{name}"),
                    None => value,
                })
            }
            Self::Names => self.decode(value),
        }
    }
}
