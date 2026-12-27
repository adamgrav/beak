//! What a merge left for the user to settle: both versions of some lines, between markers.
/// Whether `line` is a marker made of seven of `c`, and maybe a name.
fn is_marker(line: &str, c: char) -> bool {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = line.trim_start_matches(c);
    line.len() - rest.len() == 7 && (rest.is_empty() || rest.starts_with(' '))
}

/// Whether a marker is left in `text`, be it of a whole conflict or not.
pub fn has_markers(text: &str) -> bool {
    text.lines()
        .any(|line| ['<', '>'].into_iter().any(|c| is_marker(line, c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Ask;
    use crate::simulate::{Button, Scene};

    #[test]
    fn finds_markers() {
        assert!(has_markers("a\n>>>>>>> side\n") && has_markers("<<<<<<<\n"));
        assert!(!has_markers("Title\n=======\n") && !has_markers("a <<<<<<< b"));
        assert!(!has_markers("<<<<<<<< a\n") && !has_markers("<<<<<<<a\n"));
    }

    /// A merge that stopped at a conflict in "a", with "b" changed as well.
    fn merging(name: &str) -> Scene {
        let mut s = Scene::new(name);
        s.write("a", "0\n1\n2\n");
        s.write("b", "b\n");
        s.commit("start");
        s.git(&["switch", "-qc", "side"]);
        s.write("a", "0\ntheirs\n2\n");
        s.commit("theirs");
        s.git(&["switch", "-q", "main"]);
        s.write("a", "0\nours\n2\n");
        s.commit("ours");
        assert!(!s.try_git(&["merge", "side"]));
        s.write("b", "changed\n");
        s.work();
        s
    }

    #[test]
    fn asks_before_it_stages_markers() {
        let mut s = merging("markers");
        s.run(|s, _| s.stage(false, ""));
        assert!(matches!(&s.rt.state.edits.ask, Some(Ask::Markers(marked, _)) if *marked == ["a"]));
        s.press(Button::StageOthers);
        s.work();
        assert_eq!(
            s.git(&["diff", "--cached", "--name-only", "--diff-filter=M"]),
            "b\n"
        );
        assert!(!s.git(&["ls-files", "-u"]).is_empty());

        s.run(|s, _| s.stage(false, "a"));
        s.press(Button::StageAnyway);
        s.work();
        assert_eq!(s.git(&["ls-files", "-u"]), "");
    }

    #[test]
    fn leaves_conflicts_out_when_it_discards() {
        let mut s = merging("discard");
        let marked = s.text("a");
        s.run(|s, _| s.ask_to_discard("a"));
        assert!(matches!(s.rt.state.edits.ask, Some(Ask::Notice(..))));
        s.press(Button::Ok);
        s.run(|s, _| s.ask_to_discard(""));
        s.press(Button::Lose);
        s.work();
        assert_eq!((s.text("a"), s.text("b")), (marked, "b\n".to_owned()));
        assert!(!s.git(&["ls-files", "-u"]).is_empty());
    }
}
