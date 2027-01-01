//! What the hub keeps between two runs: the to-do list and the shelf, one entry per line.

use crate::config;

const MAX: usize = 200;

#[derive(Clone, PartialEq, Debug)]
pub struct Task {
    pub done: bool,
    pub text: String,
}

fn tasks(s: &str) -> Vec<Task> {
    let one = |l: &str| {
        let (done, text) = l.trim_end().split_once('\t')?;
        (!text.is_empty()).then(|| Task { done: done == "x", text: text.to_owned() })
    };
    s.lines().filter_map(one).take(MAX).collect()
}
fn text_of(list: &[Task]) -> String {
    list.iter().map(|t| format!("{}\t{}\r\n", if t.done { "x" } else { "-" }, t.text)).collect()
}

fn read(name: &str) -> String {
    std::fs::read_to_string(config::user_dir().join(name)).unwrap_or_default()
}

pub fn load_tasks() -> Vec<Task> {
    tasks(&read("list.txt"))
}
pub fn save_tasks(list: &[Task]) {
    let _ = config::write_file("list.txt", &text_of(list));
}

pub fn load_shelf() -> Vec<String> {
    read("shelf.txt").lines().map(|l| l.trim_end().to_owned()).filter(|l| !l.is_empty()).take(MAX).collect()
}
pub fn save_shelf(list: &[String]) {
    let _ = config::write_file("shelf.txt", &list.iter().map(|l| format!("{l}\r\n")).collect::<String>());
}

/// Puts new things in front; what is there already moves to the front.
pub fn put_on_shelf(list: &mut Vec<String>, new: Vec<String>) {
    let new: Vec<String> = new.into_iter().filter(|n| !n.contains(['\r', '\n'])).collect();
    list.retain(|l| !new.iter().any(|n| n.eq_ignore_ascii_case(l)));
    list.splice(0..0, new);
    list.truncate(MAX);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_file() {
        let l = tasks("-\tgym at 6\r\nx\tcall\tmum\r\nbroken\r\n-\t\r\n");
        assert_eq!(l, [Task { done: false, text: "gym at 6".into() }, Task { done: true, text: "call\tmum".into() }]);
        assert_eq!(tasks(&text_of(&l)), l);
    }
    #[test]
    fn shelf() {
        let mut l = vec!["C:\\a".to_owned(), "C:\\b".into()];
        put_on_shelf(&mut l, vec!["c:\\B".into(), "C:\\c".into()]);
        assert_eq!(l, ["c:\\B", "C:\\c", "C:\\a"]);
    }
}
