store-maintenance-title = Store Optimization
store-clean-title = Cleanup
store-clean-description = Remove unused data from /nix/store.
store-clean-hint = To free up space used by old NixOS generations, remove them in Build History first, then run cleanup.
store-maintenance-cancel = Cancel
store-clean-start = Clean
store-clean-running = Cleaning the store…
store-clean-interrupting = Interrupting cleanup…
store-clean-interrupt-failed = Could not interrupt cleanup. Try again.
store-clean-freed = Freed { $amount }.
store-clean-empty = Nothing to clean.
store-clean-completed = Cleanup complete.
store-clean-interrupted = Cleanup interrupted.
store-clean-failed = Could not clean the store. See the logs for details.
store-optimise-title = Optimization
store-optimise-description = Save space in /nix/store with hard links.
store-optimise-hint = Identical files share one copy on disk and remain available at their original paths.
store-optimise-start = Optimize
store-optimise-running = Optimizing the store…
store-optimise-interrupting = Interrupting optimization…
store-optimise-interrupt-failed = Could not interrupt optimization. Try again.
store-optimise-freed = Saved { $amount }.
store-optimise-completed = Optimization complete.
store-optimise-interrupted = Optimization interrupted.
store-optimise-failed = Could not optimize the store. See the logs for details.
store-estimate-start = Estimate
store-estimate-tooltip = Estimate how much space will be freed
store-estimate-running = Estimating size…
store-estimate-interrupting = Interrupting the estimate…
store-estimate-interrupt-failed = Could not interrupt the estimate. Try again.
store-estimate-interrupted = Estimate interrupted.
store-estimate-failed = Could not estimate the size. See the logs for details.
store-estimate-result = To be deleted: approximately { $amount } { $unit ->
    [mib] MiB
   *[gib] GiB
    }
store-estimate-help = The estimate adds up the Nix archive (NAR) sizes of the paths. Hard-linked files can share one copy on disk. The set of paths may also change before cleanup.
