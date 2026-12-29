//! The user's per-site choices. A rule for a site also covers its subdomains, and the
//! most specific rule wins.

mod forget;
mod permissions;
mod ranking;
mod route;
mod summary;

pub use crate::Route;
pub use forget::{Decision, ForgetCategory, ForgetRules};
pub use permissions::{Access, Permission, Setting, SitePermissions};
pub use ranking::{Adjusted, RankAction, RankingRules};
pub use route::RouteRules;
pub use summary::SiteReport;
