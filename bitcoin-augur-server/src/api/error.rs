use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use bitcoin_augur::AugurError;
use serde::Serialize;
use thiserror::Error;
use tracing::error;

use crate::service::CollectorError;

/// JSON error response structure
#[derive(Debug, Serialize)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
}

/// API-specific error types with proper HTTP status code mapping. Clients see the messages, so
/// they must not hold addresses, paths or credentials.
#[derive(Error, Debug)]
pub enum ApiError {
    /// Bad request - client error (400)
    #[error("Bad request: {0}")]
    BadRequest(String),

    /// There is no data for the request (404)
    #[error("Not found: {0}")]
    NotFound(String),

    /// Service unavailable - temporary issue (503)
    #[error("Service unavailable: {0}")]
    ServiceUnavailable(String),

    /// Internal server error - unexpected failure (500). The log has the details.
    #[error("Internal server error")]
    InternalError,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error_type, message) = match self {
            ApiError::BadRequest(msg) => (StatusCode::BAD_REQUEST, "bad_request", msg),
            ApiError::NotFound(msg) => (StatusCode::NOT_FOUND, "not_found", msg),
            ApiError::ServiceUnavailable(msg) => {
                (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", msg)
            }
            ApiError::InternalError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal server error".to_string(),
            ),
        };

        let body = Json(ErrorResponse {
            error: error_type.to_string(),
            message,
        });

        (status, body).into_response()
    }
}

impl From<CollectorError> for ApiError {
    fn from(err: CollectorError) -> Self {
        match err {
            CollectorError::EstimationError(AugurError::InvalidParameter(msg)) => {
                ApiError::BadRequest(msg)
            }
            CollectorError::NoFees => ApiError::ServiceUnavailable(err.to_string()),
            CollectorError::Busy => {
                ApiError::ServiceUnavailable("Too many calculations at once, try again".to_string())
            }
            err => {
                error!("Request failed: {err:#}", err = anyhow::Error::from(err));
                ApiError::InternalError
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::PersistenceError;

    #[tokio::test]
    async fn internal_errors_keep_their_details_to_the_log() {
        let private = std::io::Error::other("/home/user/mempool_data");
        let error = CollectorError::from(PersistenceError::from(private));
        let response = ApiError::from(error).into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), 1000)
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("mempool_data"));
    }
}
