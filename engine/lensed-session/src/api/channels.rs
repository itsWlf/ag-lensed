// Best guess position and color channels per render engine preset, host/py/lensed_host/channels.py.
// A channel name splits into a part (before the last slash), a layer (before the last dot), and a component; channels that share a part and a layer form a group.
// A group is a candidate when its tail (the last word of the layer, or the part when there is no layer) matches a preset name, exactly or as a suffix for names of four or more characters.
// Without a match, color falls back to the first group with red, green, and blue components that is not the position, then to a lone luminance channel Y repeated three times.

const POSITION_COMPONENTS: [[&str; 3]; 3] = [["x", "y", "z"], ["r", "g", "b"], ["red", "green", "blue"]];
const COLOR_COMPONENTS: [[&str; 3]; 3] = [["r", "g", "b"], ["red", "green", "blue"], ["x", "y", "z"]];

// Preset names in priority order; the empty name matches channels with no part and no layer.
struct Preset {
    name: &'static str,
    position: &'static [&'static str],
    color: &'static [&'static str],
}

const PRESETS: [Preset; 4] = [
    Preset {
        name: "vray",
        position: &["vraysamplerinfo", "samplerinfo", "pointworld", "pworld", "worldposition"],
        color: &["", "rgba", "rgb", "rgbcolor", "beauty"],
    },
    Preset { name: "karma", position: &["p", "pworld", "worldposition"], color: &["cd", "c", "beauty", "rgba", ""] },
    Preset { name: "arnold", position: &["p", "pworld", "position"], color: &["rgba", "", "beauty", "rgb"] },
    Preset {
        name: "generic",
        position: &["p", "pworld", "pw", "worldposition", "position", "pointworld", "samplerinfo", "wp"],
        color: &["", "rgba", "rgb", "beauty", "c", "cd", "color", "rgbcolor", "combined"],
    },
];

// The preset names, sorted.
pub fn preset_names() -> Vec<&'static str> {
    let mut names: Vec<&str> = PRESETS.iter().map(|p| p.name).collect();
    names.sort_unstable();
    names
}

fn normalize(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_ascii_digit() || c.is_ascii_lowercase()).collect()
}

struct Group {
    layer: String,
    tail: String,
    // Normalized component and channel name, in first seen order.
    components: Vec<(String, String)>,
}

impl Group {
    fn get(&self, component: &str) -> Option<&str> {
        self.components.iter().find(|(c, _)| c == component).map(|(_, n)| n.as_str())
    }

    fn pick(&self, set: &[&str; 3], exclude: &[String]) -> Option<Vec<String>> {
        let picked: Vec<String> = set.iter().filter_map(|c| self.get(c).map(String::from)).collect();
        (picked.len() == 3 && !picked.iter().any(|p| exclude.contains(p))).then_some(picked)
    }
}

fn groups(names: &[String]) -> Vec<Group> {
    let mut found: Vec<((String, String), Group)> = vec![];
    for name in names {
        let (part, rest) = name.rsplit_once('/').unwrap_or(("", name));
        let (layer, component) = rest.rsplit_once('.').unwrap_or(("", rest));
        let key = (part.to_string(), layer.to_string());
        let at = match found.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                let tail = if layer.is_empty() { part } else { layer.rsplit_once('.').map_or(layer, |(_, t)| t) };
                found.push((key, Group { layer: layer.to_string(), tail: normalize(tail), components: vec![] }));
                found.len() - 1
            }
        };
        let component = normalize(component);
        if found[at].1.get(&component).is_none() {
            found[at].1.components.push((component, name.clone()));
        }
    }
    found.into_iter().map(|(_, g)| g).collect()
}

fn matches(tail: &str, preset: &str) -> bool {
    tail == preset || (preset.len() >= 4 && tail.ends_with(preset))
}

fn pick(all: &[Group], names: &[&str], sets: &[[&str; 3]], exclude: &[String]) -> Option<Vec<String>> {
    for preset in names {
        for group in all.iter().filter(|g| matches(&g.tail, preset)) {
            for set in sets {
                // The first set whose components are all present decides, as channels.py returns only when it is outside `exclude`.
                if set.iter().all(|c| group.get(c).is_some()) {
                    if let Some(picked) = group.pick(set, exclude) {
                        return Some(picked);
                    }
                }
            }
        }
    }
    None
}

// The position and color channel names of a guess, each three channel names or None.
type Guess = (Option<Vec<String>>, Option<Vec<String>>);

// The guess for a list of channel names: (position, color), each three channel names or None.
pub fn guess(names: &[String], preset: &str) -> Result<Guess, String> {
    let table = PRESETS.iter().find(|p| p.name == preset).ok_or_else(|| format!("preset must be one of {:?}, got {preset:?}", preset_names()))?;
    let all = groups(names);
    let position = pick(&all, table.position, &POSITION_COMPONENTS, &[]);
    let exclude = position.clone().unwrap_or_default();
    let mut color = pick(&all, table.color, &COLOR_COMPONENTS, &exclude);
    if color.is_none() {
        color = all.iter().find_map(|g| COLOR_COMPONENTS[..2].iter().find_map(|set| g.pick(set, &exclude)));
    }
    if color.is_none() {
        color =
            all.iter().find(|g| g.layer.is_empty() && g.get("y").is_some() && g.get("x").is_none()).and_then(|g| g.get("y")).map(|y| vec![y.to_string(); 3]);
    }
    Ok((position, color))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn generic_guess_takes_bare_color_and_a_position_layer() {
        let (position, color) = guess(&names(&["R", "G", "B", "A", "P.X", "P.Y", "P.Z"]), "generic").unwrap();
        assert_eq!(position, Some(names(&["P.X", "P.Y", "P.Z"])));
        assert_eq!(color, Some(names(&["R", "G", "B"])));
    }

    #[test]
    fn a_lone_luminance_channel_is_repeated() {
        let (position, color) = guess(&names(&["Y", "A"]), "generic").unwrap();
        assert_eq!(position, None);
        assert_eq!(color, Some(names(&["Y", "Y", "Y"])));
    }

    #[test]
    fn parts_qualify_the_groups() {
        let (position, color) = guess(&names(&["rgba/R", "rgba/G", "rgba/B", "P/P.X", "P/P.Y", "P/P.Z"]), "generic").unwrap();
        assert_eq!(position, Some(names(&["P/P.X", "P/P.Y", "P/P.Z"])));
        assert_eq!(color, Some(names(&["rgba/R", "rgba/G", "rgba/B"])));
        assert!(guess(&[], "houdini").is_err());
        assert_eq!(preset_names(), ["arnold", "generic", "karma", "vray"]);
    }
}
