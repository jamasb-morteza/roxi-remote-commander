# بستهٔ آفلاین Agent لینوکس برای آلفا

این روش یک باینری بازبینی‌شده را همراه نصاب و واحد user-systemd بسته‌بندی می‌کند. ساخت بسته هیچ سرویسی را نصب یا اجرا نمی‌کند. خروجی را با نسخه و معماری واقعی نام‌گذاری کنید و هر بار از یک مسیر خروجی جدید استفاده کنید.

```bash
bundle=/path/to/roxi-agent-v0.1.0-alpha.1-linux-x86_64.tar.gz
bash deploy/scripts/package-agent-linux.sh /path/to/roxi-agent "$reviewed_binary_sha256" "$bundle"
```

روی مقصد لینوکسی، اول SHA-256 خود آرشیو را با مقدار دریافتی از کانال مورداعتماد مقایسه کنید؛ سپس در یک پوشهٔ خالی استخراج کنید. فایل `SHA256SUMS` داخل بسته برای بررسی خرابی فایل‌هاست، نه اثبات هویت ناشر.

```bash
archive=/path/to/roxi-agent-v0.1.0-alpha.1-linux-x86_64.tar.gz
sha256sum -- "$archive" # قبل از ادامه با مقدار مورداعتماد تطبیق دهید
mkdir roxi-agent-install
tar -xzf "$archive" -C roxi-agent-install
cd roxi-agent-install
sha256sum --strict -c SHA256SUMS &&
    bash deploy/scripts/install-agent-user.sh ./roxi-agent "$(awk '$2 == "roxi-agent" {print $1}' SHA256SUMS)"
```

نصب پیش‌فرض سرویس را راه نمی‌اندازد. برای ارتقا یا بازگشت، سرویس را به‌عنوان کاربر خودش متوقف کنید و همین مراحل را با بستهٔ تأییدشدهٔ نسخهٔ مقصد انجام دهید. دادهٔ محلی ثبت‌نام را پاک نکنید؛ پیش از ارتقای واقعی، جداگانه از دادهٔ محلی نسخهٔ پشتیبان محافظت‌شده بگیرید. سازگاری داده بین نسخه‌ها باید برای هر جفت نسخه آزمایش شود.

تست بسته: `bash deploy/tests/agent-linux-package.sh`. تست نصاب: `bash deploy/tests/agent-user-installer.sh`. اینها تست محلی با باینری نمونه و سرویس شبیه‌سازی‌شده‌اند. امضای انتشار، بسته‌بندی سرور و پذیرش روی میزبان جدا هنوز گیت‌های باز `ALPHA-11` هستند.
