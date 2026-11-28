use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Vault đang khóa")]
    Locked,
    #[error("Vault đã được khởi tạo")]
    AlreadyInitialized,
    #[error("Vault chưa được khởi tạo")]
    NotInitialized,
    #[error("Sai master password")]
    WrongPassword,
    #[error("Không tìm thấy: {0}")]
    NotFound(String),
    #[error("Dữ liệu không hợp lệ: {0}")]
    Invalid(String),
    #[error("Bị từ chối: {0}")]
    Denied(String),
    #[error("Lỗi cơ sở dữ liệu: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Lỗi IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("Lỗi mã hóa / giải mã dữ liệu")]
    Crypto,
    #[error("Lỗi JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Lỗi HTTP: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Bản đồng bộ dùng mật khẩu khác — hãy nhập mật khẩu của bản đồng bộ")]
    SyncPassword,
    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Locked => "locked",
            AppError::AlreadyInitialized => "already_initialized",
            AppError::NotInitialized => "not_initialized",
            AppError::WrongPassword => "wrong_password",
            AppError::NotFound(_) => "not_found",
            AppError::Invalid(_) => "invalid",
            AppError::Denied(_) => "denied",
            AppError::Db(_) => "db",
            AppError::Io(_) => "io",
            AppError::Crypto => "crypto",
            AppError::Json(_) => "json",
            AppError::Http(_) => "http",
            AppError::SyncPassword => "sync_password",
            AppError::Other(_) => "other",
        }
    }
}

#[derive(Serialize)]
struct ErrorDto<'a> {
    code: &'a str,
    message: String,
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErrorDto {
            code: self.code(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;

pub fn other(msg: impl Into<String>) -> AppError {
    AppError::Other(msg.into())
}
