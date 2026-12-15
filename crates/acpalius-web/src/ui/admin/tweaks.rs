//! The fine settings of a service as a form: one card per group, one typed
//! field per setting of the service's table. An empty field leaves the
//! setting to the service.

use std::collections::{BTreeMap, HashMap};

use acpalius_core::tweaks::{self, Group, Kind, Service, Tweaks, Value};

use crate::i18n::Texts;

/// One setting, ready for the template.
pub(super) struct Row {
    pub name: String,
    pub key: &'static str,
    pub help: &'static str,
    pub default: &'static str,
    /// `number`, `switch` or `choice`.
    pub kind: &'static str,
    pub min: u32,
    pub max: u32,
    pub unit: &'static str,
    pub words: Vec<&'static str>,
    /// What is stored: a number, `on`, `off` or a word; empty when unset.
    pub value: String,
}

pub(super) struct Card {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

fn title(t: &Texts, group: Group) -> &'static str {
    match group {
        Group::Connections => t.tweak_group_connections,
        Group::Memory => t.tweak_group_memory,
        Group::Storage => t.tweak_group_storage,
        Group::Timeouts => t.tweak_group_timeouts,
        Group::Performance => t.tweak_group_performance,
        Group::Logging => t.tweak_group_logging,
        Group::Security => t.tweak_group_security,
    }
}

/// The form field name of a setting.
fn name(key: &str) -> String {
    format!("t_{key}")
}

/// The cards of a service; a group with no setting has no card.
pub(super) fn cards(service: Service, stored: &Tweaks, t: &Texts) -> Vec<Card> {
    Group::ALL
        .into_iter()
        .filter_map(|group| {
            let rows: Vec<Row> = tweaks::fields(service)
                .iter()
                .filter(|field| field.group == group)
                .map(|field| {
                    let (kind, min, max, unit, words) = match field.kind {
                        Kind::Int { min, max, unit } => ("number", min, max, unit, Vec::new()),
                        Kind::Bool => ("switch", 0, 0, "", Vec::new()),
                        Kind::Choice(words) => ("choice", 0, 0, "", words.to_vec()),
                    };
                    let value = match stored.get(field.key) {
                        Some(Value::Bool(true)) => "on".to_owned(),
                        Some(Value::Bool(false)) => "off".to_owned(),
                        Some(other) => other.to_string(),
                        None => String::new(),
                    };
                    Row {
                        name: name(field.key),
                        key: field.key,
                        help: if t.code_tag == "tr" {
                            field.help_tr
                        } else {
                            field.help_en
                        },
                        default: field.default,
                        kind,
                        min,
                        max,
                        unit: unit.trim(),
                        words,
                        value,
                    }
                })
                .collect();
            (!rows.is_empty()).then(|| Card {
                title: title(t, group),
                rows,
            })
        })
        .collect()
}

/// The settings a posted form asks for, or `None` when a value does not fit.
pub(super) fn parse(service: Service, form: &HashMap<String, String>) -> Option<Tweaks> {
    let mut values = BTreeMap::new();
    for field in tweaks::fields(service) {
        let Some(text) = form.get(&name(field.key)) else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let value = match field.kind {
            Kind::Int { .. } => Value::Int(text.parse().ok()?),
            Kind::Bool => match text {
                "on" => Value::Bool(true),
                "off" => Value::Bool(false),
                _ => return None,
            },
            Kind::Choice(_) => Value::Word(text.to_owned()),
        };
        values.insert(field.key.to_owned(), value);
    }
    Tweaks::new(service, values).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::EN;

    fn form(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn an_empty_form_sets_nothing() {
        let parsed = parse(Service::Mariadb, &form(&[("t_wait_timeout", " ")])).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn typed_values_are_read_by_the_kind_of_their_field() {
        let parsed = parse(
            Service::Mariadb,
            &form(&[
                ("t_wait_timeout", "600"),
                ("t_skip_name_resolve", "on"),
                ("t_innodb_flush_method", "O_DIRECT"),
                ("_csrf", "ignored"),
                ("t_not_a_setting", "1"),
            ]),
        )
        .unwrap();
        assert_eq!(parsed.get("wait_timeout"), Some(&Value::Int(600)));
        assert_eq!(parsed.get("skip_name_resolve"), Some(&Value::Bool(true)));
        assert_eq!(
            parsed.get("innodb_flush_method"),
            Some(&Value::Word("O_DIRECT".into()))
        );
        assert_eq!(parsed.values().len(), 3);
    }

    #[test]
    fn a_value_that_does_not_fit_refuses_the_whole_form() {
        for pair in [
            ("t_wait_timeout", "abc"),
            ("t_wait_timeout", "-1"),
            ("t_wait_timeout", "99999999"),
            ("t_skip_name_resolve", "maybe"),
            ("t_innodb_flush_method", "rm -rf"),
        ] {
            assert!(
                parse(Service::Mariadb, &form(&[pair])).is_none(),
                "{pair:?}"
            );
        }
    }

    #[test]
    fn every_setting_is_on_exactly_one_card() {
        for service in [
            Service::Mariadb,
            Service::Postgresql,
            Service::Redis,
            Service::Openresty,
        ] {
            let shown: usize = cards(service, &Tweaks::default(), &EN)
                .iter()
                .map(|card| card.rows.len())
                .sum();
            assert_eq!(shown, tweaks::fields(service).len());
        }
    }
}
