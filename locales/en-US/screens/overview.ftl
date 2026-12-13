overview-unconfigured = Specify a repository in settings
overview-repository = Using repository { $path }
overview-repository-working-copy =
    { $state ->
        [missing] Working copy: —
        [dirty] Working copy: { $branch }, commit { $commit } (dirty)
       *[clean] Working copy: { $branch }, commit { $commit }
    }
overview-repository-pending = Will switch to: { $branch }, commit { $commit }
overview-repository-branch = branch { $name }
overview-repository-detached = Detached HEAD
overview-repository-no-commit = —
overview-add-to-boot = Add to boot
overview-add-to-boot-help = Updates the boot menu and sets this configuration as the default. To apply it immediately, also enable “Activate”.
overview-activate = Activate
overview-build = Build
overview-apply = Apply
overview-download = Download changes
overview-git-unavailable = Git is unavailable. Install it or add it to PATH to download changes.
overview-download-running = Downloading changes…
overview-download-success = The local branch is up to date.
overview-download-unchanged = No changes. The local branch is already up to date.
overview-download-path = Could not access or create the repository at the configured path.
overview-download-not-repository = The configured path already exists and must point to the root of a Git working copy.
overview-download-origin = The Git remote does not match the GitHub repository in Settings.
overview-download-local-changes = Save local changes elsewhere or stash them before downloading.
overview-download-inspect = Could not check the working copy.
overview-download-clone = Could not clone the branch from GitHub. Check the repository, branch, and access token in Settings.
overview-download-fetch = Could not fetch the branch from GitHub. Check the branch and access token in Settings.
overview-download-checkout = Could not check out the downloaded revision.
overview-download-revision = Could not verify that the selected branch matches the downloaded revision.
overview-rebuild-tool-unavailable = System updates require an executable at { $program }.
overview-rebuild-requires-revision = Download the selected branch before updating the system.
overview-rebuild-step-inspect = Checking the repository
overview-rebuild-step-authorize = Requesting permission to apply the configuration
overview-rebuild-step-build = Building the configuration
overview-rebuild-download = { $status } ↓ { $done } { overview-rebuild-download-unit }
overview-rebuild-download-total = { $status } ↓ { $done } / { $total } { overview-rebuild-download-unit }
overview-rebuild-download-speed = { $progress } · { $speed } { overview-rebuild-download-unit }/s
overview-rebuild-download-unit = { $unit ->
    [bytes] B
    [kib] KiB
    [mib] MiB
   *[gib] GiB
    }
overview-rebuild-step-register = Registering the system generation
overview-rebuild-step-boot = Updating the bootloader
overview-rebuild-step-activate = Activating the configuration
overview-rebuild-step-switch = Updating the bootloader and activating the configuration
overview-rebuild-running = { $step }…
overview-journal-interrupt = Interrupt
overview-rebuild-interrupting = Interrupting the operation…
overview-rebuild-build-success = The configuration was built.
overview-rebuild-activate-success = The configuration is active now.
overview-rebuild-boot-success = The new system is selected for the next boot. The current session is unchanged.
overview-rebuild-switch-success = The configuration is active now and selected for the next boot.
overview-rebuild-cancelled = Authentication was cancelled.
overview-rebuild-authorization = Could not authorize the update. Check polkit and the graphical authentication agent.
overview-rebuild-exited = Step “{ $step }” failed (exit code { $code }).
overview-rebuild-interrupted = Step “{ $step }” was interrupted.
overview-rebuild-launch-failed = Could not start step “{ $step }”.
overview-rebuild-wait-failed = Could not determine the result of step “{ $step }”.
overview-rebuild-invalid-repository = Could not verify the working copy. Check the repository in Settings and download changes.
overview-rebuild-hostname = Could not determine the system hostname.
overview-rebuild-invalid-path = Could not use the repository path as a flake reference.
overview-rebuild-missing-flake = Could not find flake.nix in the configured subdirectory.
overview-rebuild-build-result = The build result is unavailable. Build the configuration again.
overview-rebuild-build-outdated = The repository changed. Build the configuration again.
overview-journal-title = Logs
overview-show-journal = Show log
overview-hide-journal = Hide log
overview-search-journal = Search logs (Ctrl+F)
overview-search-placeholder = Find in logs
overview-search-previous = Previous match
overview-search-next = Next match
overview-search-close = Close search
overview-search-count = { $current } / { $total }
overview-journal-history = View past logs
overview-journal-history-date = { DATETIME_LOCAL($timestamp, pattern: "%-m/%-d/%Y, %-I:%M:%S %p") }
overview-journal-history-banner = Session { overview-journal-history-date }
overview-journal-history-errors = Errors: { $count }
overview-journal-history-loading = Loading log history…
overview-journal-history-loading-log = Loading logs…
overview-journal-history-empty = No past logs yet
overview-journal-history-list-error = Could not load log history
overview-journal-history-read-error = Could not read the log file
overview-journal-history-close = Return to current logs
overview-delete-archived-journal = Delete logs from this session
overview-journal-delete-confirm = Delete logs?
overview-journal-delete-actions = Actions: { $count }
overview-journal-delete-cancel = Cancel
overview-journal-delete-confirm-button = Delete
overview-journal-history-delete-active = The log files for this session are in use
overview-journal-history-delete-error = Could not delete logs from this session
overview-copy-journal = Copy log
overview-clear-journal = Clear log
overview-journal-empty = Command output will appear here.

overview-cache-load-error = Could not read the saved cache details. Open Cache Settings to forget them or connect the cache again.
overview-cache-expired = The token for cache { $cache } expired at { $date }.
overview-cache-expiring = The token for cache { $cache } expires soon, at { $date }.
overview-rebuild-step-history = Preparing build history
overview-rebuild-history-error = Could not read or save build history.
overview-rebuild-busy = Another window is already building or applying a configuration. Try again when it finishes.
overview-rebuild-lock-error = Could not lock the build file in the application state directory.
overview-rebuild-target-unavailable = The selected configuration is unavailable or already active. Refresh the build history.
