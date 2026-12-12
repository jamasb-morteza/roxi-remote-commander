# Sourced by the installer and the isolated release-compatibility fixture.
# The pinned Laravel Rust 0.2.0 CLI emits a plain, non-TTY three-column
# listing. Accept only unique registered, applied migrations. Inspect the
# status column, not words such as "pending" inside a migration name.
alpha_migration_status_current() {
    LC_ALL=C awk '
        NF==0 {next}
        NF==3 && $1=="Migration" && $2=="Batch" && $3=="Status" {
            if (++headers != 1 || rows != 0) bad=1
            next
        }
        $1 ~ /^[0-9][0-9][0-9][0-9]_[0-9][0-9]_[0-9][0-9]_[0-9][0-9][0-9][0-9][0-9][0-9]_[A-Za-z0-9_]+$/ {
            if (headers != 1 || NF != 3 || $2 !~ /^[1-9][0-9]*$/ || $3 != "ran" || seen[$1]++) bad=1
            rows++
            next
        }
        {bad=1}
        END {exit !(headers==1 && rows>0 && !bad)}
    '
}
