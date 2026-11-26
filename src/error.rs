use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
pub type Result<T> = std::result::Result<T, AppError>;
#[derive(Debug)]
pub struct AppError(pub StatusCode, pub String);
impl AppError {
    pub fn bad(msg: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, msg.into())
    }
    pub fn forbidden() -> Self {
        Self(
            StatusCode::FORBIDDEN,
            "Você não tem acesso a esta ação.".into(),
        )
    }
    pub fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "Não encontrado.".into())
    }
    pub fn unauthorized() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "Entre na sua conta para continuar.".into(),
        )
    }
}
impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(ref db) = e {
            if db.is_unique_violation() {
                return Self(
                    StatusCode::CONFLICT,
                    "Este identificador já está em uso.".into(),
                );
            }
        }
        tracing::error!(error=%e,"database error");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Não foi possível concluir. Tente novamente.".into(),
        )
    }
}
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
