//! The TLS that downloads use: the system's on iOS, rustls everywhere else.

#[cfg(target_os = "ios")]
mod ios;
#[cfg(not(target_os = "ios"))]
mod other;

#[cfg(target_os = "ios")]
pub(crate) use ios::config;
#[cfg(not(target_os = "ios"))]
pub(crate) use other::config;
