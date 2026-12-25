//! Android `android.webkit.CookieManager` JNI bridge for capturing all WebView
//! cookies (including `HttpOnly` session cookies such as Doubao `sessionid`,
//! Kagi `kagi_session`, Gemini `__Secure-1PSID`, ChatGPT next-auth, etc.).
//!
//! NSH's `nsh-platform-android` initializes `ndk_context::android_context()`
//! once per process before any app Rust code runs, so we obtain the active
//! `JavaVM` from `ndk-context` cleanly with no custom `JNI_OnLoad`.

/// Reads and merges all cookies stored by Android WebView's `CookieManager`
/// for `urls` (including `HttpOnly` cookies). On non-Android platforms returns
/// an empty list.
#[cfg(target_os = "android")]
pub fn get_cookies_for_urls(urls: &[&str]) -> Result<Vec<(String, String)>, String> {
    use jni::{
        JavaVM,
        objects::{JObject, JString, JValue},
    };

    let ctx = ndk_context::android_context();
    let vm_ptr = ctx.vm();
    if vm_ptr.is_null() {
        return Err("Android JavaVM is not initialized".to_string());
    }

    // SAFETY: NSH initializes ndk_context with a valid process-global JavaVM*.
    let vm = unsafe { JavaVM::from_raw(vm_ptr.cast()) }
        .map_err(|e| format!("JavaVM::from_raw failed: {e}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("JNI attach_current_thread failed: {e}"))?;

    let cm_class = env
        .find_class("android/webkit/CookieManager")
        .map_err(|e| format!("find CookieManager failed: {e}"))?;

    let cm_obj = env
        .call_static_method(
            cm_class,
            "getInstance",
            "()Landroid/webkit/CookieManager;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|e| format!("CookieManager.getInstance() failed: {e}"))?;

    if cm_obj.is_null() {
        return Err("CookieManager.getInstance() returned null".to_string());
    }

    // Flush in-memory WebView cookies so newly set login cookies are visible.
    let _ = env.call_method(&cm_obj, "flush", "()V", &[]);

    let mut headers: Vec<String> = Vec::new();
    for &url in urls {
        let jurl = env
            .new_string(url)
            .map_err(|e| format!("JNI new_string failed: {e}"))?;
        let jurl_obj = JObject::from(jurl);
        let res = env
            .call_method(
                &cm_obj,
                "getCookie",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&jurl_obj)],
            )
            .and_then(|v| v.l());

        if let Ok(cookie_obj) = res {
            if !cookie_obj.is_null() {
                let jstr = JString::from(cookie_obj);
                if let Ok(rust_str) = env.get_string(&jstr) {
                    let s: String = rust_str.into();
                    if !s.trim().is_empty() {
                        headers.push(s);
                    }
                }
            }
        }
        // Clear any pending JNI exception so subsequent URLs still succeed.
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
    }

    let refs: Vec<&str> = headers.iter().map(String::as_str).collect();
    Ok(pask_cli::login::merge_cookie_headers(refs))
}

#[cfg(not(target_os = "android"))]
pub fn get_cookies_for_urls(_urls: &[&str]) -> Result<Vec<(String, String)>, String> {
    Ok(Vec::new())
}
