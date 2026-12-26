# نسخه اندروید نیتیو / Native Android

## فارسی

این مخزن سورس اصلی دسکتاپ RattleCraft است (`rune-app` + `rust-engine`) که به‌صورت
**نیتیو برای اندروید** بیلد می‌شود؛ نه نسخه HTML و نه پوسته WebView. همان رابط
دسکتاپی، همان موتور Rust و همان ابزارها روی گوشی اجرا می‌شوند.

- **یک نسخه:** «Photoshop Mobile» با چیدمان کامل دسکتاپ (Desktop Design)،
  کوچک‌شده برای صفحه گوشی. نسخه کشویی قبلی به دستور صاحب پروژه حذف شد.
  پکیج همان هویت نسخه DD قبلی را نگه داشته تا روی همان نصب آپدیت شود و
  فقط نامش Photoshop Mobile شود؛ نسخه کشویی قدیمی را دستی حذف کن.
- معماری: فقط `arm64-v8a`، بیلد ریلیز بهینه
- حداقل اندروید: ۸ (API 26)؛ هدف: اندروید ۱۵ (API 35)
- بازکردن و ذخیره فایل با انتخاب‌گر رسمی اندروید (Storage Access Framework)
  انجام می‌شود؛ فایل انتخابی به حافظه داخلی برنامه می‌آید و خروجی به همان
  مقصدی که انتخاب کرده‌ای نوشته می‌شود. ذخیره‌های بعدی همان سند در همان
  جلسه، همان فایل انتخابی را به‌روز می‌کنند.
- تنظیمات برنامه در حافظه داخلی خود برنامه ذخیره می‌شود.

### بیلد

بیلد رسمی با GitHub Actions انجام می‌شود
(`.github/workflows/android.yml`) و APK ریلیز به‌عنوان artifact منتشر
می‌شود؛ تگ نسخه (`v*`) آن را در GitHub Release می‌گذارد.
Rune با نسخه دقیق `22b484a2f18bfcabee83166f44f3e084381db019` کنار این مخزن
قرار می‌گیرد، چون `rune-app/Cargo.toml` به `../../rune-upstream` اشاره می‌کند.

بیلد دستی روی سیستم خودت (Rust و Android SDK/NDK و `kotlinc` لازم است):

```sh
git clone https://github.com/anomalyco/rune ../rune-upstream
git -C ../rune-upstream checkout 22b484a2f18bfcabee83166f44f3e084381db019
rustup target add aarch64-linux-android
cargo run --release --manifest-path ../rune-upstream/crates/rune-cli/Cargo.toml -- \
  android build \
  --manifest-path rune-app/Cargo.toml \
  --android-manifest rune-app/AndroidManifest.xml \
  --res android/res \
  --release --abi arm64-v8a --strip symbols --out-dir out
```

APK با کلید دیباگ امضا می‌شود تا روی گوشی خودت نصب شود؛ برای انتشار عمومی
باید کلید انتشار خودت را بدهی (`--keystore`).

### نسخه وب

نسخه وب بخش فرعی است و همان‌طور که بالادست ساخته، با `tools/build-web.sh`
بیلد می‌شود؛ در Actions هم artifact جداگانه دارد.

## English

This repository is the original RattleCraft desktop source (`rune-app` +
`rust-engine`) built **natively for Android** — not the HTML build and not a
WebView wrapper. The same desktop workspace, Rust engine, and tools run on the
phone through Rune's native Android host (`dev.rune.RuneActivity`).

- ABI: `arm64-v8a` only, optimized release build
- Min SDK 26, target SDK 35 (Android 15)
- Open/save/export go through the Storage Access Framework
  (`Tx::pick_file` / `Tx::pick_save_file`); see `rune-app/src/android_files.rs`
  for the bridge to the application's path-based file code.
- The entry point is `rune::android_main!(start)` in `rune-app/src/lib.rs`;
  `start` is the exact function the desktop program runs.

CI (`.github/workflows/android.yml`) builds the release APK and, secondarily,
the web page. The APK is debug-signed for sideloading; pass `--keystore` for a
release key.

## License

Apache-2.0, as upstream. See `LICENSE` and `ATTRIBUTION.md`. RattleCraft is by
codejunkie99; the function set and command names were inspired by PhotoCraft.
Rune is by Anomaly (MIT).


## مرحله بعد (ثبت‌شده، هنوز ساخته نشده)

کیبورد کامپیوتری داخل برنامه برای میان‌برها (مثل Ctrl+D و بقیه دستورهایی که
روی گوشی نمی‌شود زد): با دستور صاحب پروژه برای مرحله بعد نگه داشته شده و در
این نسخه پیاده نشده است.
