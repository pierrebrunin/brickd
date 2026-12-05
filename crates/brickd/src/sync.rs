//! Verrous qui survivent à une panique.
//!
//! Avec `Mutex::lock().unwrap()`, une panique pendant que le verrou est
//! tenu le rend « empoisonné » : chaque accès suivant panique à son tour et
//! le démon entier s'arrête (moteurs compris). L'état protégé reste
//! utilisable ; on le récupère et on le signale.

use std::sync::{Mutex, MutexGuard};

pub trait LockExt<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| {
            tracing::error!(
                "{}",
                tr!(
                    "verrou récupéré après une panique",
                    "lock recovered after a panic"
                )
            );
            self.clear_poison();
            e.into_inner()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn verrou_empoisonne_recupere() {
        let m = Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _g = m2.lock().unwrap();
            panic!("panique volontaire");
        })
        .join();
        assert!(m.is_poisoned());
        *m.locked() += 1;
        assert_eq!(*m.locked(), 2);
        assert!(!m.is_poisoned());
    }
}
