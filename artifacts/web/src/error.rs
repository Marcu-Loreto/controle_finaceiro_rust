use axum::http::StatusCode;

#[derive(Debug)]
pub enum AppError {
    /// Mensagem segura para exibir ao usuário.
    Invalid(String),
    Forbidden,
    NotFound,
    TooMany,
    Internal(anyhow::Error),
}

pub type Result<T> = std::result::Result<T, AppError>;

impl AppError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::TooMany => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
    pub fn message(&self) -> String {
        match self {
            Self::Invalid(m) => m.clone(),
            Self::Forbidden => "Você não tem permissão para esta ação.".into(),
            Self::NotFound => "Registro não encontrado nesta casa.".into(),
            Self::TooMany => "Muitas tentativas. Aguarde alguns minutos.".into(),
            Self::Internal(_) => "Algo deu errado. Tente novamente.".into(),
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}
impl std::error::Error for AppError {}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(d) = &e {
            match d.code().as_deref() {
                Some("23505") => return Self::Invalid("Já existe um registro igual.".into()),
                Some("23503") => {
                    return Self::Invalid("Referência inválida para esta casa.".into());
                }
                Some("23514") => return Self::Invalid("Valor fora do permitido.".into()),
                _ => {}
            }
        }
        Self::Internal(e.into())
    }
}
impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        Self::Internal(e)
    }
}
