# Sourced before allocating any disposable stage resources. Both harnesses
# reserve the same fixed loopback application ports. Not a job scheduler lock.
qa_runtime_dir="/run/user/$(id -u)"
[[ -d "$qa_runtime_dir" && -O "$qa_runtime_dir" && ! -L "$qa_runtime_dir" ]]
[[ ! -L "$qa_runtime_dir/roxi-qa-stage-ports.lock" ]]
exec 9>"$qa_runtime_dir/roxi-qa-stage-ports.lock"
if ! flock -n 9; then
    echo 'Another restricted QA harness owns the fixed stage ports' >&2
    exit 2
fi
