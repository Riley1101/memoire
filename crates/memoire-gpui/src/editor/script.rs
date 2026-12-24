//! Where a screenplay's elements sit on the page.
//!
//! The numbers are the US script page's, as every screenwriting program
//! sets it: Letter paper, Courier 12pt at six lines to the inch, a 1.5-inch
//! left margin and a 1-inch right one, so the text column is 6 inches and
//! sixty characters wide. Indents here are inches from the column's left
//! edge (1.5 inches from the paper's).

use editor_core::ScriptElement;

/// The column, in ems of Courier: sixty characters at 0.6em each.
pub const COLUMN_EMS: f32 = 36.;

/// Courier's leading on a script page: 12pt type on 12pt lines.
pub const LEADING: f32 = 1.;

/// An element's left indent and width in inches, `None` for the rest of the
/// column. Transitions and centred text are placed by alignment instead.
pub fn indent(element: ScriptElement) -> (f32, Option<f32>) {
    match element {
        // 3.7 inches from the paper's edge.
        ScriptElement::Character => (2.2, None),
        // 3.1 inches, to about 5.
        ScriptElement::Parenthetical => (1.6, Some(1.9)),
        // 2.5 to 6.
        ScriptElement::Dialogue => (1.0, Some(3.5)),
        ScriptElement::SceneHeading
        | ScriptElement::Action
        | ScriptElement::Transition
        | ScriptElement::Centered => (0., None),
    }
}

/// Blank lines above and below an element. Neighbours share the larger of
/// the two, so a speech sits straight under its name and a scene heading
/// gets two lines above it.
pub fn lines_around(element: ScriptElement) -> (f32, f32) {
    match element {
        ScriptElement::SceneHeading => (2., 1.),
        ScriptElement::Character => (1., 0.),
        ScriptElement::Parenthetical | ScriptElement::Dialogue => (0., 0.),
        ScriptElement::Action | ScriptElement::Transition | ScriptElement::Centered => (1., 1.),
    }
}

/// Whether a line of action is Fountain the page doesn't print: a section
/// (`# Act One`), a synopsis (`= …`), a note (`[[…]]`) or the boneyard.
pub fn is_aside(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('#')
        || text.starts_with('=') && !text.starts_with("===")
        || text.starts_with("[[") && text.trim_end().ends_with("]]")
        || text.starts_with("/*")
}

/// What an empty element shows: its name, and the key that moves on.
pub fn hint(element: ScriptElement) -> &'static str {
    match element {
        ScriptElement::SceneHeading => "INT. SCENE HEADING - DAY",
        ScriptElement::Action => "Action — Tab for a character",
        ScriptElement::Character => "CHARACTER",
        ScriptElement::Parenthetical => "(parenthetical)",
        ScriptElement::Dialogue => "Dialogue",
        ScriptElement::Transition => "CUT TO:",
        ScriptElement::Centered => "Centered",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asides_are_what_the_page_leaves_out() {
        assert!(is_aside("# ACT ONE"));
        assert!(is_aside("= She finds the bank moved."));
        assert!(is_aside("[[too quick?]]"));
        assert!(is_aside("/* cut */"));
        assert!(!is_aside("She waits."));
        assert!(!is_aside("[[a note]] then action"));
    }

    #[test]
    fn speech_stays_inside_the_column() {
        for element in ScriptElement::ALL {
            let (left, width) = indent(element);
            assert!(left + width.unwrap_or(6. - left) <= 6.);
        }
    }
}
