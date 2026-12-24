#!/bin/sh
# Stands in for the CLI of an agent. A test starts it by a link of its own and
# puts next to the link, in `run`, what it should do.
here=${0%/*}
. "$here/run"
