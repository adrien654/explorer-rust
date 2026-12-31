//! Tout ce qui touche au Shell Windows.
//!
//! Regle : le code susceptible de charger des extensions tierces (icones,
//! miniatures, menus, copies) ne s'execute que dans un processus enfant.
pub mod assoc;
pub mod chrome;
pub mod clipboard;
pub mod dragout;
pub mod host;
pub mod menu;
pub mod ops;
pub mod proto;
pub mod secure;
pub mod util;
pub mod worker;
