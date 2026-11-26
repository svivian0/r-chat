use crate::error::{AppError, Result};

pub fn text(value: &str, label: &str, min: usize, max: usize) -> Result<String> {
    let value = value.trim();
    if !(min..=max).contains(&value.chars().count())
        || value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(AppError::bad(format!(
            "{label}: use entre {min} e {max} caracteres."
        )));
    }
    Ok(value.to_owned())
}
pub fn handle(value: &str) -> Result<String> {
    let value = value.trim().trim_start_matches('@').to_ascii_lowercase();
    if !(3..=24).contains(&value.len())
        || !value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(AppError::bad(
            "O @ deve ter 3 a 24 letras, números ou sublinhado.",
        ));
    }
    Ok(value)
}
pub fn password(value: &str) -> Result<()> {
    if value.chars().count() < 12 || value.len() > 128 {
        return Err(AppError::bad(
            "Use uma senha de ao menos 12 caracteres e no máximo 128 bytes.",
        ));
    }
    Ok(())
}
pub fn can_moderate(master: bool, role: Option<&str>) -> bool {
    master || role == Some("admin")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permissions_and_validation() {
        assert!(can_moderate(true, None));
        assert!(can_moderate(false, Some("admin")));
        assert!(!can_moderate(false, Some("member")));
        assert!(!can_moderate(false, None));
        assert_eq!(handle(" @Alice_23 ").unwrap(), "alice_23");
        assert!(handle("admin'; DROP TABLE users;").is_err());
        assert!(text("  ", "Mensagem", 1, 4000).is_err());
        assert!(password("curta").is_err());
    }
}
