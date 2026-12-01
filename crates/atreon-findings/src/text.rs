//! Text-field checks shared by findings and the handoff.

/// A single line of at most `max` characters without control characters.
pub(crate) fn check_single_line(field: &str, text: &str, max: usize) -> Result<(), String> {
    if text.chars().count() > max {
        return Err(format!("{field} must be at most {max} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!(
            "{field} must be a single line without control characters"
        ));
    }
    Ok(())
}

/// Text of at most `max` characters; newlines and tabs are the only control
/// characters allowed.
pub(crate) fn check_multiline(field: &str, text: &str, max: usize) -> Result<(), String> {
    if text.chars().count() > max {
        return Err(format!("{field} must be at most {max} characters"));
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(format!(
            "{field} must not contain control characters other than newlines and tabs"
        ));
    }
    Ok(())
}
