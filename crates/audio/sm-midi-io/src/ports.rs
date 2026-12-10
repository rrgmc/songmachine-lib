//! MIDI port naming, matching, filtering, and `midir` enumeration/opening helpers.

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

/// Disambiguates repeated system port names in order (`NAME`, `NAME #2`, `NAME #3`, ...).
///
/// Order is preserved so each returned name aligns with the system port list at the same index.
#[must_use]
pub fn unique_names(system: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::with_capacity(system.len());
    for name in system {
        let seen = system
            .iter()
            .take(names.len())
            .filter(|n| *n == name)
            .count();
        names.push(match seen {
            0 => name.clone(),
            n => format!("{name} #{}", n + 1),
        });
    }
    names
}

/// Finds the port matching `pattern`: exact match first, then case-insensitive exact match, then
/// first case-insensitive substring match.
#[must_use]
pub fn find_port<'a>(names: &'a [String], pattern: &str) -> Option<&'a str> {
    let lower = pattern.to_lowercase();
    names
        .iter()
        .find(|name| *name == pattern)
        .or_else(|| names.iter().find(|name| name.to_lowercase() == lower))
        .or_else(|| {
            names
                .iter()
                .find(|name| name.to_lowercase().contains(&lower))
        })
        .map(String::as_str)
}

/// Substrings identifying built-in OS software synthesizers and loopback ports (matched ignoring
/// case).
const SOFTWARE_PORTS: &[&str] = &[
    "gs wavetable",
    "general midi synth",
    "loopback",
    "iac driver",
    "midi through",
];

/// Whether `name` is one of the operating system's built-in software ports.
#[must_use]
pub fn is_software_port(name: &str) -> bool {
    let name = name.to_lowercase();
    SOFTWARE_PORTS.iter().any(|part| name.contains(part))
}

/// Filters out built-in OS software ports, leaving hardware and user-configured virtual ports.
#[must_use]
pub fn device_ports(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .filter(|name| !is_software_port(name))
        .collect()
}

/// Advances through the cycle `None -> names[0] -> ... -> names[n-1] -> None`.
///
/// A `current` pattern counts as the port it matches; a `current` matching nothing resets to
/// `None`.
#[must_use]
pub fn next_choice(names: &[String], current: Option<&str>) -> Option<String> {
    let at = match current {
        None => 0,
        Some(pattern) => find_port(names, pattern)
            .and_then(|name| names.iter().position(|n| n == name))
            .map_or(names.len(), |i| i + 1),
    };
    let next = (at + 1) % (names.len() + 1);
    next.checked_sub(1).map(|i| names[i].clone())
}

/// Truncates `name` to at most `max` characters, appending an ellipsis (`…`) without trailing
/// whitespace when shortened.
#[must_use]
pub fn short_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_owned();
    }
    let mut short: String = name.chars().take(max.saturating_sub(1)).collect();
    short.truncate(short.trim_end().len());
    short.push('…');
    short
}

/// Lists the system's current MIDI output port names, disambiguated with [`unique_names`].
pub fn list_outputs(client_name: &str) -> Result<Vec<String>, String> {
    let output = MidiOutput::new(client_name).map_err(|e| e.to_string())?;
    let raw: Vec<String> = output
        .ports()
        .iter()
        .filter_map(|port| output.port_name(port).ok())
        .collect();
    Ok(unique_names(&raw))
}

/// Lists the system's current MIDI input port names, disambiguated with [`unique_names`].
pub fn list_inputs(client_name: &str) -> Result<Vec<String>, String> {
    let input = MidiInput::new(client_name).map_err(|e| e.to_string())?;
    let raw: Vec<String> = input
        .ports()
        .iter()
        .filter_map(|port| input.port_name(port).ok())
        .collect();
    Ok(unique_names(&raw))
}

/// Opens the MIDI output port whose disambiguated name equals `port_name`.
///
/// Returns `Ok(None)` if no currently listed port has that name.
pub fn open_output(
    client_name: &str,
    port_name: &str,
) -> Result<Option<MidiOutputConnection>, String> {
    let output = MidiOutput::new(client_name).map_err(|e| e.to_string())?;
    let ports = output.ports();
    let raw: Vec<String> = ports
        .iter()
        .map(|port| output.port_name(port).unwrap_or_default())
        .collect();
    let names = unique_names(&raw);
    let Some(index) = names.iter().position(|name| name == port_name) else {
        return Ok(None);
    };
    output
        .connect(&ports[index], client_name)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Opens the MIDI input port whose disambiguated name equals `port_name`.
///
/// Returns `Ok(None)` if no currently listed port has that name.
pub fn open_input<F, T>(
    client_name: &str,
    port_name: &str,
    ignore: Ignore,
    callback: F,
    data: T,
) -> Result<Option<MidiInputConnection<T>>, String>
where
    F: FnMut(u64, &[u8], &mut T) + Send + 'static,
    T: Send + 'static,
{
    let mut input = MidiInput::new(client_name).map_err(|e| e.to_string())?;
    input.ignore(ignore);
    let ports = input.ports();
    let raw: Vec<String> = ports
        .iter()
        .map(|port| input.port_name(port).unwrap_or_default())
        .collect();
    let names = unique_names(&raw);
    let Some(index) = names.iter().position(|name| name == port_name) else {
        return Ok(None);
    };
    input
        .connect(&ports[index], client_name, callback, data)
        .map(Some)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_cycle_passes_over_the_systems_software_ports() {
        let list = names(&[
            "Digital Keyboard-1",
            "General MIDI Synth",
            "Loopback App (",
            "Loopback App ( #2",
            "MD-BT01",
            "Microsoft GS Wavetable Synth",
            "IAC Driver Bus 1",
            "Midi Through Port-0",
            "loopMIDI Port",
        ]);
        let devices = device_ports(list);
        assert_eq!(devices, ["Digital Keyboard-1", "MD-BT01", "loopMIDI Port"]);
        assert_eq!(
            next_choice(&devices, None).as_deref(),
            Some("Digital Keyboard-1")
        );
        assert_eq!(
            next_choice(&devices, Some("MD-BT01")).as_deref(),
            Some("loopMIDI Port")
        );
        assert_eq!(next_choice(&devices, Some("loopMIDI Port")), None);
        assert_eq!(
            next_choice(&devices, Some("Microsoft GS Wavetable Synth")),
            None
        );
    }

    #[test]
    fn a_pattern_matches_exactly_first_then_ignoring_case_then_within() {
        let list = names(&["Keystation 49", "Port 1", "Port 10", "port 1"]);
        assert_eq!(find_port(&list, "Port 1"), Some("Port 1"));
        assert_eq!(find_port(&list, "port 1"), Some("port 1"));
        assert_eq!(find_port(&list, "PORT 10"), Some("Port 10"));
        assert_eq!(find_port(&list, "keystation"), Some("Keystation 49"));
        assert_eq!(find_port(&list, "ort"), Some("Port 1"));
        assert_eq!(find_port(&list, "Roland"), None);
        assert_eq!(find_port(&[], "x"), None);
    }

    #[test]
    fn the_cycle_goes_through_none_and_every_port() {
        let list = names(&["A synth", "B module"]);
        assert_eq!(next_choice(&list, None).as_deref(), Some("A synth"));
        assert_eq!(
            next_choice(&list, Some("A synth")).as_deref(),
            Some("B module")
        );
        assert_eq!(next_choice(&list, Some("B module")), None);
        assert_eq!(next_choice(&list, Some("module")), None);
        assert_eq!(next_choice(&list, Some("gone")).as_deref(), None);
        assert_eq!(next_choice(&[], None), None);
    }

    #[test]
    fn repeated_names_are_numbered_in_the_systems_order() {
        let system = names(&["Loop", "Synth", "Loop", "Loop"]);
        assert_eq!(
            unique_names(&system),
            names(&["Loop", "Synth", "Loop #2", "Loop #3"])
        );
        assert_eq!(
            find_port(&unique_names(&system), "loop #2"),
            Some("Loop #2")
        );
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(short_name("Short", 10), "Short");
        assert_eq!(
            short_name("Microsoft GS Wavetable Synth", 12),
            "Microsoft G…"
        );
    }
}
