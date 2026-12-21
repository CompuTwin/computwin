# Set handles of the root scope (RT-ARCH-1009). Appended to the evaluator program with the host
# contract in place: `host_query kind mode pattern` returns {id count} and `host_chunk id from n`
# returns up to n paths of set `id` from the `from`th, in flat order (see constraints_query.rs).
#
# A pattern query of the root scope returns {} (no match), the handle of the match (one), or a list of
# ONE set handle `s<id>` that stands for all its matches (two or more). The commands that read the
# elements of a list are aliased in the author's interpreter to the procs below, which see a set as
# its matches. A set is expanded only as far as the script asks: `llength` adds counts, `lindex` and
# `lrange` fetch the slice they name, and `foreach` (and lsort, lsearch, lreverse, lassign) expand the
# lists they are given, refusing with the command budget's own error when a set is longer than the
# commands that remain.
set set_info [dict create]
set robj_count 0
set robj_ids [dict create]
set robj_info [dict create]
# Interned handle of an exact object of the root scope: one per (kind, path).
proc root_obj {kind path} {
 global robj_count robj_ids robj_info
 set key [list $kind $path]
 if {[dict exists $robj_ids $key]} { return [dict get $robj_ids $key] }
 set id r$robj_count
 incr robj_count
 dict set robj_ids $key $id
 dict set robj_info $id $key
 return $id
}
# The result of a pattern query of the root scope.
proc sets_result {kind mode pattern} {
 global set_info
 lassign [host_query $kind $mode $pattern] id count
 if {$count == 0} { return {} }
 if {$count == 1} { return [list [root_obj $kind [lindex [host_chunk $id 0 1] 0]]] }
 sets_ensure
 # The text of a handle is unlike any author text: a leak into a value is found by it (`normalize`).
 set handle set#$id
 dict set set_info $handle [list $id $count $kind]
 return [list $handle]
}
# Handles of equal sets are one target (RT-ARCH-1009): the first handle made of a set (by the host's
# structural digest) stands for it in every clause, and the set is named by its first member in flat
# order in the words of a conflict, as the flat evaluator, which expands both handles, reports it.
set set_canon [dict create]
set set_canon_of [dict create]
set set_label [dict create]
proc sets_canon {handle} {
 global set_info set_canon set_canon_of set_label
 if {[dict exists $set_canon_of $handle]} { return [dict get $set_canon_of $handle] }
 lassign [dict get $set_info $handle] id count kind
 lassign [host_ask D $id] tag fields
 if {$tag ne {H} || [llength $fields] != 2} { error {invalid host reply to a set digest request} }
 lassign $fields digest first
 set key [list $kind $digest]
 if {![dict exists $set_canon $key]} {
  dict set set_canon $key $handle
  dict set set_label $handle $first
 }
 set canonical [dict get $set_canon $key]
 dict set set_canon_of $handle $canonical
 return $canonical
}
proc sets_label {handle} {
 global set_label
 set canonical [sets_canon $handle]
 return [dict get $set_label $canonical]
}
proc sets_is {element} {
 global set_info
 return [dict exists $set_info $element]
}
# The handles of `n` matches of a set from the `from`th.
proc sets_slice_of {handle from n} {
 global set_info
 lassign [dict get $set_info $handle] id count kind
 set out {}
 foreach path [host_chunk $id $from $n] { lappend out [root_obj $kind $path] }
 return $out
}
# Every member of one set as a handle, in flat order, streamed in chunks (no budget check: the
# caller is a host command that makes one object per member, as the flat evaluator does).
proc sets_members {handle} {
 global set_info
 set count [lindex [dict get $set_info $handle] 1]
 set out {}
 for {set from 0} {$from < $count} {incr from 4096} {
  lappend out {*}[sets_slice_of $handle $from 4096]
 }
 return $out
}
# The members of a list of handles, a set replaced by its member handles in place.
proc sets_flatten {list} {
 set out {}
 foreach element $list {
  if {[sets_is $element]} { lappend out {*}[sets_members $element] } else { lappend out $element }
 }
 return $out
}
proc sets_total {list} {
 global set_info
 set total 0
 foreach element $list {
  if {[sets_is $element]} { incr total [lindex [dict get $set_info $element] 1] } else { incr total }
 }
 return $total
}
# The commands the script may still run, or -1 when the budget is not set.
proc sets_budget_left {} {
 global rt_command_limit
 if {![info exists rt_command_limit]} { return -1 }
 # `info` is a hidden command of the author's interpreter when the evaluator runs it.
 if {[catch {interp invokehidden rt info cmdcount} used]} { set used [interp eval rt {info cmdcount}] }
 return [expr {$rt_command_limit - $used}]
}
proc sets_expand {list} {
 global set_info
 set left [sets_budget_left]
 set out {}
 foreach element $list {
  if {![sets_is $element]} { lappend out $element; continue }
  set count [lindex [dict get $set_info $element] 1]
  if {$left >= 0 && $count > $left} {
   error "a list of $count matches is longer than the $left commands that remain (resource budget constraint_commands)" {} {TCL LIMIT COMMAND}
  }
  for {set from 0} {$from < $count} {incr from 4096} {
   lappend out {*}[sets_slice_of $element $from 4096]
  }
 }
 return $out
}
# A wrapper stands for the command it replaces: the evaluator's command counter and budget must
# read as if the author's own llength, foreach, ... had run. A wrapper call that costs `n` more
# commands than the native one (an inlined native counts none) charges `n`: the budget grows by `n`
# and the count reported drops by `n` (`sets_overhead`).
set sets_overhead 0
proc sets_charge {n} {
 global sets_overhead rt_command_limit
 incr sets_overhead $n
 if {[info exists rt_command_limit]} { incr rt_command_limit $n }
 set limit [interp limit rt command -value]
 if {$limit ne {}} { interp limit rt command -value [expr {$limit + $n}] }
}
proc sets_llength {list} { return [sets_total $list] }
# An index of `lindex`/`lrange`: an integer, `end` or `end-N`/`end+N`, against a list of `total`.
proc sets_index {text total} {
 if {[string is integer -strict $text]} { return $text }
 if {[regexp {^end([+-][0-9]+)?$} $text -> delta]} {
  if {$delta eq {}} { set delta 0 }
  return [expr {$total - 1 + $delta}]
 }
 error "bad index \"$text\": must be integer?\[+-\]integer? or end?\[+-\]integer?"
}
proc sets_lrange {list first last} {
 set total [sets_total $list]
 set a [sets_index $first $total]
 set b [sets_index $last $total]
 if {$a < 0} { set a 0 }
 if {$b >= $total} { set b [expr {$total - 1}] }
 set out {}
 set position 0
 foreach element $list {
  global set_info
  set width 1
  if {[sets_is $element]} { set width [lindex [dict get $set_info $element] 1] }
  set lo $position
  set hi [expr {$position + $width - 1}]
  incr position $width
  if {$hi < $a} { continue }
  if {$lo > $b} { break }
  if {$width == 1 && ![sets_is $element]} { lappend out $element; continue }
  set from [expr {max($a, $lo) - $lo}]
  set upto [expr {min($b, $hi) - $lo}]
  lappend out {*}[sets_slice_of $element $from [expr {$upto - $from + 1}]]
 }
 return $out
}
proc sets_lindex {list args} {
 if {[llength $args] == 0} { return $list }
 if {[llength $args] > 1} { return [lindex [sets_expand $list] {*}$args] }
 set total [sets_total $list]
 set at [sets_index [lindex $args 0] $total]
 if {$at < 0 || $at >= $total} { return {} }
 return [lindex [sets_lrange $list $at $at] 0]
}
# Commands that take a list: the list operand is expanded and the master's native command runs.
proc sets_lsort {args} {
 sets_charge 2
 lset args end [sets_expand [lindex $args end]]
 return [lsort {*}$args]
}
proc sets_lreverse {list} { sets_charge 2; return [lreverse [sets_expand $list]] }
proc sets_lsearch {args} {
 sets_charge 2
 lset args end-1 [sets_expand [lindex $args end-1]]
 return [lsearch {*}$args]
}
# Aliases that make the author's interpreter see a set as its matches. They are installed when the
# first set is made (`sets_ensure`), so a script that never holds a set runs exactly the commands
# it ran before. The commands that define them are hidden in the evaluator's interpreter.
set sets_installed 0
proc sets_do {interp args} {
 if {[lindex $args 0] in [$interp hidden]} { return [$interp invokehidden {*}$args] }
 return [$interp eval $args]
}
proc sets_ensure {} {
 global sets_installed
 if {!$sets_installed} { sets_install rt }
}
proc sets_install {interp} {
 global sets_installed sets_overhead
 set sets_installed 1
 # The commands of this procedure that run in the author's interpreter are not the author's.
 incr sets_overhead 6
 # The author's own list commands are kept under native names for the procedures below.
 sets_do $interp rename llength nllength
 sets_do $interp rename lindex nlindex
 sets_do $interp rename lassign nlassign
 interp alias $interp join {} sets_join
 interp alias $interp lreplace {} sets_lreplace
 interp alias $interp linsert {} sets_linsert
 interp alias $interp llength {} sets_llength
 interp alias $interp lindex {} sets_lindex
 interp alias $interp lrange {} sets_lrange_checked
 interp alias $interp lsort {} sets_lsort
 interp alias $interp lreverse {} sets_lreverse
 interp alias $interp lsearch {} sets_lsearch
 # `foreach` runs in the author's scope, so it is a procedure of the author's interpreter over the
 # native command: the lists it is given are expanded first.
 # `lassign` assigns in the caller's scope, so it is a procedure of the author's interpreter too;
 # the host side builds the command that runs there with the lists expanded.
 sets_do $interp proc lassign {list args} {
  return [uplevel 1 [sets_rewrite_lassign $list $args]]
 }
 interp alias $interp sets_rewrite_foreach {} sets_rewrite_foreach
 interp alias $interp sets_rewrite_lassign {} sets_rewrite_lassign
 sets_do $interp rename foreach sets_native_foreach
 # The body is never copied or run by a wrapper: tailcall runs the native command in the caller's
 # frame with the author's own body object, so the lines the evaluator reports are the file's.
 sets_do $interp proc foreach {args} {
  tailcall sets_native_foreach {*}[sets_rewrite_foreach $args]
 }
}
proc sets_rewrite_lassign {list names} {
 sets_charge 5
 return [list nlassign [sets_expand $list] {*}$names]
}
proc sets_rewrite_foreach {arguments} {
 sets_charge 5
 set last [expr {[llength $arguments] - 1}]
 for {set i 1} {$i < $last} {incr i 2} { lset arguments $i [sets_expand [lindex $arguments $i]] }
 return $arguments
}
# `join`, `lreplace` and `linsert` take the list operand as its members.
proc sets_join {list args} { sets_charge 2; return [join [sets_expand $list] {*}$args] }
proc sets_lreplace {list first last args} { sets_charge 2; return [lreplace [sets_expand $list] $first $last {*}$args] }
proc sets_linsert {list index args} { sets_charge 2; return [linsert [sets_expand $list] $index {*}$args] }
proc sets_lrange_checked {list first last} { return [sets_lrange $list $first $last] }
