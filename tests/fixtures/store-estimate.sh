#!/bin/sh
set -eu
case "${0##*/}" in
    nix-store)
        [ "$*" = '--gc --print-dead' ]
        echo 'looking for roots' >&2
        if [ "$TEST_MODE" = interrupt ]; then
            trap 'echo producer-interrupted >&2; exit 130' INT
            echo producer-ready >&2
            sleep 5
            exit 1
        fi
        i=0
        while [ "$i" -lt "$TEST_PATH_COUNT" ]; do
            printf '/nix/store/path-%s\n' "$i"
            i=$((i + 1))
        done
        [ "$TEST_MODE" != list-failure ]
        ;;
    nix)
        [ "$*" = 'path-info --size --json --json-format 2 --no-pretty --stdin --extra-experimental-features nix-command' ]
        echo 'reading path information' >&2
        if [ "$TEST_MODE" = interrupt ]; then
            trap 'echo consumer-interrupted >&2; exit 130' INT
            echo consumer-ready >&2
            sleep 5
            exit 1
        fi
        printf '{"info":{'
        count=0
        while IFS= read -r path; do
            [ "$path" = "/nix/store/path-$count" ]
            if [ "$count" -eq 0 ]; then
                bytes=3384
            else
                printf ','
                bytes=4440
            fi
            if [ "$TEST_MODE" = missing-path ] && [ "$count" -eq 0 ]; then
                printf '"path-%s":null' "$count"
                printf "don't know how to build these paths:\n  %s\n" "$path" >&2
            else
                printf '"path-%s":{"references":["unused metadata"],"narSize":%s}' "$count" "$bytes"
            fi
            count=$((count + 1))
        done
        [ "$count" -eq "$TEST_PATH_COUNT" ]
        printf '},"storeDir":"/nix/store","version":2}\n'
        [ "$TEST_MODE" != query-failure ]
        ;;
    *) exit 1 ;;
esac
