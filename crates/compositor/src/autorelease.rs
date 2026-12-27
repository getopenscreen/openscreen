//! Un pool d'autorelease par frame, pour les threads que macOS ne draine jamais.
//!
//! Metal, CoreVideo, IOSurface et VideoToolbox rendent des objets autoreleased (command
//! buffers, encodeurs, dictionnaires de propriétés d'IOSurface…). Sans pool en place, le
//! runtime les range dans un pool implicite qui n'est vidé qu'à la mort du thread. Or l'export
//! tourne sur un worker libuv, qui vit autant que l'app, et la preview sur son thread de rendu,
//! qui vit autant que la vue : mesuré (#1693), ~13 500 objets en attente par export de 40 s,
//! qui retiennent leurs IOSurfaces d'un export à l'autre jusqu'à ce que l'app soit relancée.
//!
//! `FramePool` pousse un pool à sa création et le vide à son `Drop`. Posé en tête d'un tour
//! de boucle, il suit les `break`, `continue` et `?` sans rien changer au flot. Ailleurs que
//! sur macOS, il ne fait rien.
//!
//! Sa création est `unsafe` : le runtime d'Apple exige que les pools d'un thread soient vidés
//! dans l'ordre inverse de leur création, et un garde public laisserait du code sûr lâcher un
//! pool extérieur avant un pool intérieur, ce qui fait avorter le runtime.

#[cfg(target_os = "macos")]
mod imp {
    extern "C" {
        fn objc_autoreleasePoolPush() -> *mut std::ffi::c_void;
        fn objc_autoreleasePoolPop(pool: *mut std::ffi::c_void);
    }

    pub struct FramePool(*mut std::ffi::c_void);

    impl FramePool {
        /// # Safety
        ///
        /// Le garde doit rester une variable locale, lâchée à la fin de sa portée : ni déplacé,
        /// ni rangé dans une structure, ni lâché à la main. Ainsi deux pools d'un même thread
        /// sont toujours vidés dans l'ordre inverse de leur création.
        pub unsafe fn new() -> FramePool {
            FramePool(unsafe { objc_autoreleasePoolPush() })
        }
    }

    impl Drop for FramePool {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::FramePool;
        use objc::rc::WeakPtr;
        use objc::runtime::Object;
        use objc::{class, msg_send, sel, sel_impl};

        #[test]
        fn what_a_frame_autoreleases_is_freed_when_its_pool_drops() {
            let weak = {
                // SAFETY: local guard, dropped at the end of this block.
                let _pool = unsafe { FramePool::new() };
                let weak = unsafe {
                    let obj: *mut Object = msg_send![class!(NSObject), new];
                    let obj: *mut Object = msg_send![obj, autorelease];
                    WeakPtr::new(obj)
                };
                assert!(!weak.load().is_null(), "alive while its pool is in place");
                weak
            };
            assert!(weak.load().is_null(), "freed once the pool is popped");
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub struct FramePool;

    impl FramePool {
        /// # Safety
        ///
        /// Same contract as on macOS, kept so call sites read the same on every OS.
        pub unsafe fn new() -> FramePool {
            FramePool
        }
    }
}

pub use imp::FramePool;
