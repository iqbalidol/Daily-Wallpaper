@echo off
findstr /n /c:"spawn" /c:"Arc<AtomicUsize>" /c:"NetMsg::Entry" /c:"FeedFinished" /c:"write_cache" /c:"load_cached_wallpapers" /c:"list_source" /c:"deferred_feed" /c:"show_builtin" /c:"startup_refresh_pending" /c:"apply_selected" src\main.rs
