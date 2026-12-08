//! The lock keeper: a tiny hidden helper process (`roafk.exe --lock-keeper`).
//!
//! Multi-instance works by holding Roblox's single-instance lock (a named mutex) before any client
//! starts. If RoAFK itself held it, closing RoAFK would drop the lock and Roblox would start
//! sorting its running clients out. So this helper holds it instead and stays alive after RoAFK
//! closes. It quits on its own once RoAFK and every Roblox client are gone.
use crate::win;
use std::thread::sleep;
use std::time::Duration;

const SYNCHRONIZE: u32 = 0x0010_0000;

pub fn run() {
    unsafe {
        // Only one keeper at a time.
        let me = win::wide("Local\\RoAFK_keeper");
        let guard = win::CreateMutexW(std::ptr::null(), 0, me.as_ptr());
        if guard == 0 || win::GetLastError() == win::ERROR_ALREADY_EXISTS {
            return;
        }

        let ready_name = win::wide("Local\\RoAFK_keeper_ready");
        let quit_name = win::wide("Local\\RoAFK_keeper_quit");
        let roafk_name = win::wide("Local\\RoAFK_single_instance");
        let lock_name = win::wide("ROBLOX_singletonMutex");
        let ready = win::CreateEventW(std::ptr::null(), 1, 0, ready_name.as_ptr()); // set while we hold the lock
        let quit = win::CreateEventW(std::ptr::null(), 1, 0, quit_name.as_ptr()); // RoAFK sets this to stop us

        let mut lock: isize = 0;
        let mut idle_ticks = 0u32;
        loop {
            // Take the lock whenever nobody else has it (e.g. after leftover clients were closed).
            if lock == 0 {
                let h = win::CreateMutexW(std::ptr::null(), 1, lock_name.as_ptr());
                if h != 0 {
                    if win::GetLastError() == win::ERROR_ALREADY_EXISTS {
                        win::CloseHandle(h); // someone else holds it; try again next tick
                    } else {
                        lock = h;
                        win::SetEvent(ready);
                    }
                }
            }

            if quit != 0 && win::WaitForSingleObject(quit, 0) == 0 {
                break;
            }

            // Leave once RoAFK is closed AND no Roblox client is left.
            let roafk = win::OpenMutexW(SYNCHRONIZE, 0, roafk_name.as_ptr());
            let roafk_running = roafk != 0;
            if roafk_running {
                win::CloseHandle(roafk);
            }
            if !roafk_running && win::roblox_pids().is_empty() {
                idle_ticks += 1;
            } else {
                idle_ticks = 0;
            }
            if idle_ticks >= 6 {
                break; // ~3 seconds of nothing left to protect
            }
            sleep(Duration::from_millis(500));
        }

        win::ResetEvent(ready);
        if lock != 0 {
            win::CloseHandle(lock);
        }
        win::CloseHandle(guard);
    }
}
