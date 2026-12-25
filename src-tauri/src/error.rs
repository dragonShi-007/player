use serde::Serialize;

/// 前端看到的错误：只有给人看的中文说明和一个粗粒度的类别，不带内部路径或堆栈。
#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    Invalid,
    NotFound,
    Busy,
    Unavailable,
    NoSpace,
    Internal,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
    pub fn invalid(message: impl Into<String>) -> Self { Self::new(ErrorKind::Invalid, message) }
    pub fn not_found(message: impl Into<String>) -> Self { Self::new(ErrorKind::NotFound, message) }
    pub fn busy(message: impl Into<String>) -> Self { Self::new(ErrorKind::Busy, message) }
    pub fn unavailable(message: impl Into<String>) -> Self { Self::new(ErrorKind::Unavailable, message) }
    pub fn internal(message: impl Into<String>) -> Self { Self::new(ErrorKind::Internal, message) }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        // 磁盘满单独提示，其余 IO 错误不暴露路径
        if error.raw_os_error() == Some(28) || error.raw_os_error() == Some(112) {
            return Self::new(ErrorKind::NoSpace, "磁盘空间不足，请释放空间后重试");
        }
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::not_found("本地文件已被移走或删除"),
            _ => Self::internal(format!("本地文件读写失败：{}", error.kind())),
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(format!("数据格式无效：{error}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;
