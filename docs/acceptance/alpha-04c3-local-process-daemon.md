# ALPHA-04C.3 — opt-in local Process daemon

On a disposable Linux Store with a locally disabled managed profile and the isolated loopback Process gateway, use:

    roxi-agent daemon-process-pilot-isolated DIR
    roxi-agent process-pilot-inspect DIR PROFILE JOB ROOT
    roxi-agent process-pilot-status DIR PROFILE
    roxi-agent process-pilot-approve DIR PROFILE CONSENT
    roxi-agent process-pilot-close DIR PROFILE

Approval requires a TTY, displays the exact fixed-recipe approval body, and sends the matching digest and one-use consent ID to the same-UID socket. Inspect only fetches the offer; it does not claim it. Network work in Inspect does not run on the control loop. The exclusive profile owner prevents concurrent pilot, enrollment, certificate, or ordinary connection changes. Close invalidates pending consent or requests local cancellation while retaining ownership until the active job drains. Process still uses shared limits and overlapping workspace leases. The normal daemon cannot enable this path. No new executable, arbitrary command, custom environment, or PID interface is introduced.

The integration fixture validates the same-UID socket through real loopback OAuth, mTLS and a native subprocess. It verifies no claim before approval, rejection of a wrong digest and consent replay, refusal to enable the same profile while consent is pending, and a durable successful Hub receipt. The CLI non-TTY gate is tested separately; the fixture uses direct local control to submit consent, not an interactive human terminal.

Subsequent scoped development recovery and mixed-lane acceptance is recorded in [alpha-04c3-process-recovery.md](alpha-04c3-process-recovery.md). It adds process-pilot-reconcile, startup journal recovery, lost authorization/completion replies, stalled Check, actual crash, cancellation and mixed live revocation. Initial Claim reply loss through full lease expiry, production activation and external deployment remain separate release gates.
