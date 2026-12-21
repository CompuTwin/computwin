# Trusted host. All author code executes in the safe interpreter below.
set t_boot [clock milliseconds]
set t_loaded $t_boot
set t_script $t_boot
set t_paths $t_boot
# Per-kind path vectors share interned values; ordinal bases preserve handles.
# Handles retain their original o<ordinal>/d<ordinal> spellings.
set object_count 0
set input_object_count 0
set query_bases [dict create]
set query_binary [dict create]
set query_paths [dict create]
set registry [dict create]
set assignments [dict create]
set hard_clauses [dict create]
set clause_origins [dict create]
set facts [dict create]
set defaults [dict create]
set configurable [dict create]
set active_file {}
# Objects the author creates or derives while the script runs (planes, contracts, wiring rules, lanes, crossbars,
# assemblies): ids x<ordinal>, kept apart from the streamed inventory so their ordinals never
# interleave with its per-kind ranges.
set dyn_count 0
set dyn [dict create]
set dyn_ids [dict create]
set dyn_paths [dict create]
set constraint_failures {}
set constraint_failure_codes {}
set active_operation [list {} {} {} {}]
# Block structure (RT-ARCH-814 step 4b.3): per term of the block tree (a derived module type), its
# module, its own cells (rendered relative path to child term), the pins of those cells, its own nets
# and, for the top term, its ports. blk_terms is 0 when the caller supplied no block structure.
# Pins, nets and ports are buses (step 4b.3d): a dict of the name to {width offset upto}; a bit
# `name[i]` is never listed, it is resolved by name and index (blk_member) and interned on first use.
# blk_pattern_limit bounds the bits a -glob or -regexp query enumerates (set by the host).
set blk_pattern_limit 1000000
set blk_terms 0
# The term of the design's top module: the root scope of a script.
set blk_top 0
set blk_by_module [dict create]
set blk_declared [dict create]
# The block being evaluated: its term, the body lambda, and the file line of the current_block
# command (line 1 of the body is the rest of that line).
set cur_term -1
set cur_lambda {}
set cur_base 0
set bodies_run 0
# Domain references of scopes below a block (`cell:name`), checked after every body has run.
set pending_refs {}
# Set while a failure is reported at a line the host already knows (an error raised by plain Tcl in a body).
set forced_origin {}
# Set by the host when the evaluation has no inventory of the design's objects (only the block
# structure): a query of the root scope is then answered by the host over the query channel
# (`host_query`, `host_chunk`) and returns handles of root objects (r<n>) and sets (s<n>).
set host_queries 0
# The statistics record is written only when the caller asks (block structure or stage timing).
set emit_stats 0
# Objects of a block are interned per (term, kind, relative path) as b<ordinal>.
set bobj_count 0
proc decode {hex} { encoding convertfrom utf-8 [binary format H* $hex] }
proc encode {text} { binary scan [encoding convertto utf-8 $text] H* result; return $result }
proc emit {fields} { set encoded {}; foreach value $fields { lappend encoded [encode $value] }; puts [join $encoded "\t"] }
# --- host query channel (RT-ARCH-1009): one request line on stdout, one reply line on stdin.
# A request is its tag (Q or E) and hex fields, tab separated; a reply is R (set id, count), P
# (paths) or X (message), the same way. The host answers each line as it reads it.
proc host_ask {tag args} {
 set fields [list $tag]
 foreach value $args { lappend fields [encode $value] }
 puts [join $fields "\t"]
 flush stdout
 if {[gets stdin line] < 0} { error {the host closed the query channel} }
 set reply [split $line "\t"]
 set decoded {}
 foreach field [lrange $reply 1 end] { lappend decoded [decode $field] }
 if {[lindex $reply 0] eq {X}} { error [lindex $decoded 0] }
 return [list [lindex $reply 0] $decoded]
}
# host_query kind mode pattern -> {set-id count}
proc host_query {kind mode pattern} {
 lassign [host_ask Q $kind $mode $pattern] tag fields
 if {$tag ne {R} || [llength $fields] != 2} { error {invalid host reply to a query} }
 return $fields
}
# host_chunk id from count -> the paths of the set from the from-th, at most count of them
proc host_chunk {id from count} {
 lassign [host_ask E $id $from $count] tag fields
 if {$tag ne {P}} { error {invalid host reply to a chunk request} }
 return $fields
}
# --- end host query channel
# Diagnose the host before constructing the safe interpreter. Older Tcl
# runtimes can otherwise fail while hiding commands, before author code runs.
if {[info patchlevel] ne {9.0.4}} {
 emit [list TCL_UNSUPPORTED [info patchlevel]]
 error {unsupported Tcl runtime}
}
proc object_exists {id} {
 global object_count input_object_count dyn bobj_info robj_info set_info
 if {[info exists bobj_info($id)]} { return 1 }
 if {[dict exists $robj_info $id] || [dict exists $set_info $id]} { return 1 }
 if {[dict exists $dyn $id]} { return 1 }
 if {![regexp {^([od])(0|[1-9][0-9]*)$} $id -> prefix ordinal]} { return 0 }
 return [expr {$ordinal < $object_count && (($ordinal < $input_object_count && $prefix eq {o}) || ($ordinal >= $input_object_count && $prefix eq {d}))}]
}
proc object {id} {
 global query_paths query_bases dyn bobj_info robj_info set_info
 if {[info exists bobj_info($id)]} { return $bobj_info($id) }
 if {[dict exists $robj_info $id]} { return [dict get $robj_info $id] }
 # A set stands for all its matches: its kind, and the text `set:<host set id>` for a path.
 if {[dict exists $set_info $id]} { return [list [lindex [dict get $set_info $id] 2] set:[lindex [dict get $set_info $id] 0]] }
 if {[dict exists $dyn $id]} { return [dict get $dyn $id] }
 if {![object_exists $id]} { fail "invalid constraint collection handle $id" }
 set ordinal [string range $id 1 end]
 dict for {kind base} $query_bases {
  set paths [dict get $query_paths $kind]
  if {$ordinal >= $base && $ordinal < $base+[llength $paths]} {
   return [list $kind [lindex $paths [expr {$ordinal-$base}]]]
  }
 }
 error {invalid constraint inventory handle range}
}
# Read `count` list elements spread over lines of at most 4096 elements each.
proc read_block_elements {input count} {
 set elements {}
 while {[llength $elements] < $count} {
  if {[gets $input chunk] < 0} { error {missing constraint block elements} }
  set width [llength $chunk]
  if {$width == 0 || $width > 4096 || [llength $elements]+$width > $count} { error {invalid constraint block element chunk} }
  lappend elements {*}$chunk
  unset chunk
 }
 return $elements
}
# The block section: one record per term of the block tree, in term order.
#   blocks <terms>
#   term <label> <module> <cells> <pins> <nets> <ports>
#   <2*cells elements: rendered relative cell path and child term (or -1)>
#   <4*pins elements> <4*nets elements> <4*ports elements>: per bus its name, width, offset, and 1
#   when its range ascends (`[0:7]`, upto) or 0 when it descends (`[7:0]`)
#   declared <modules>, then the declared module names
proc load_blocks {input count} {
 global blk_terms blk_label blk_module blk_cells blk_pins blk_nets blk_ports blk_by_module blk_declared
 if {![string is integer -strict $count] || $count < 1} { error {invalid constraint block count} }
 for {set term 0} {$term < $count} {incr term} {
  if {[gets $input head] < 0} { error {missing constraint block term} }
  if {[llength $head] != 7 || [lindex $head 0] ne {term}} { error {invalid constraint block term record} }
  lassign $head tag label module ncells npins nnets nports
  foreach n [list $ncells $npins $nnets $nports] {
   if {![string is integer -strict $n] || $n < 0} { error {invalid constraint block term size} }
  }
  set blk_label($term) $label
  set blk_module($term) $module
  dict lappend blk_by_module $module $term
  set cells [dict create]
  foreach {path child} [read_block_elements $input [expr {2*$ncells}]] {
   if {![string is integer -strict $child] || $child < -1 || $child >= $count} { error {invalid constraint block child term} }
   dict set cells $path $child
  }
  if {[dict size $cells] != $ncells} { error {duplicate constraint block cell} }
  set blk_cells($term) $cells
  foreach {name n array} [list pins $npins blk_pins nets $nnets blk_nets ports $nports blk_ports] {
   set members [dict create]
   foreach {path width offset upto} [read_block_elements $input [expr {4*$n}]] {
    if {![string is integer -strict $width] || $width < 0 || ![string is integer -strict $offset] || $upto ni {0 1}} { error "invalid constraint block $name bus" }
    dict set members $path [list $width $offset $upto]
   }
   if {[dict size $members] != $n} { error "duplicate constraint block $name" }
   set ${array}($term) $members
  }
 }
 if {[gets $input head] < 0 || [llength $head] != 2 || [lindex $head 0] ne {declared} || ![string is integer -strict [lindex $head 1]]} { error {invalid constraint block declared-module record} }
 foreach module [read_block_elements $input [lindex $head 1]] { dict set blk_declared $module 1 }
 set blk_terms $count
}
# This channel is opened only by the trusted host. Author Tcl never receives a
# file handle, source command, or executable object initialization text.
proc load_objects {path} {
 global object_count input_object_count query_paths query_bases t_paths
 set kinds [dict create cell 0 port 1 pin 2 net 3 domain 4]
 set input [open $path r]
 fconfigure $input -encoding utf-8 -translation lf
 if {[gets $input version] < 0} { set version {} }
 if {$version ne {computwin.constraint-inventory.v1}} { error "unsupported constraint inventory format: found $version, accepted computwin.constraint-inventory.v1" }
 if {[gets $input count] < 0 || ![string is integer -strict $count] || $count < 0} { error {invalid constraint inventory path count} }
 # Both text and parsed-list temporaries are bounded, including under the
 # installed Python/Tcl runtime. Preserve every unique path and its ordinal.
 set paths {}
 while {[llength $paths] < $count} {
  if {[gets $input chunk] < 0} { error {missing constraint inventory paths} }
  set width [llength $chunk]
  if {$width == 0 || $width > 4096 || [llength $paths]+$width > $count} { error {invalid constraint inventory path chunk} }
  lappend paths {*}$chunk
  unset chunk
 }
 set t_paths [clock milliseconds]
 if {[gets $input expected] < 0 || ![string is integer -strict $expected] || $expected < 0} { error {invalid constraint inventory shape} }
 set loaded 0
 set current_kind {}
 set current_rank -1
 set kind_paths {}
 while {[gets $input rows] >= 0} {
  # The optional block section follows the last object row and ends the snapshot.
  if {[lindex $rows 0] eq {blocks}} {
   if {[llength $rows] != 2} { error {invalid constraint block section} }
   load_blocks $input [lindex $rows 1]
   if {[gets $input trailing] >= 0} { error {unexpected data after the constraint block section} }
   break
  }
  set width [expr {[llength $rows]-1}]
  if {$width <= 0 || $width > 4096} { error {invalid constraint inventory row chunk} }
  incr loaded $width
  if {$loaded > $expected} { error {invalid constraint inventory row count} }
  set kind [lindex $rows 0]
  if {$kind ne $current_kind} {
   set rank [dict get $kinds $kind]
   if {$rank <= $current_rank} { error {invalid constraint inventory kind order} }
   if {$current_rank >= 0} { dict set query_paths $current_kind $kind_paths }
   set current_rank $rank
   set current_kind $kind
   dict set query_bases $kind $object_count
   set kind_paths {}
  }
  set ordinals [lrange $rows 1 end]
  # The row the host writes is a kind and plain decimal ordinals: one pattern match and one
  # maximum vouch for the whole chunk, and one `lmap` reads the paths. Any other row (a damaged or
  # hand-edited inventory) takes the check of each ordinal in turn, which names the first bad one.
  if {[regexp {^[a-z]+(?: +(?:0|[1-9][0-9]{0,14}))+ *$} $rows] && [tcl::mathfunc::max {*}$ordinals] < $count} {
   lappend kind_paths {*}[lmap ordinal $ordinals { lindex $paths $ordinal }]
  } else {
   foreach ordinal $ordinals {
    if {![string is integer -strict $ordinal] || $ordinal < 0 || $ordinal >= $count} { error {invalid constraint inventory path ordinal} }
    lappend kind_paths [lindex $paths $ordinal]
   }
  }
  set object_count $loaded
  unset rows
 }
 close $input
 if {$loaded != $expected} { error {invalid constraint inventory row count} }
 if {$current_rank >= 0} { dict set query_paths $current_kind $kind_paths }
 set input_object_count $object_count
}
proc origin {} {
 global active_file cur_term cur_lambda cur_base forced_origin
 if {$forced_origin ne {}} { return $forced_origin }
 if {$cur_term >= 0} {
  # Inside a current_block body the commands run in a lambda whose line 1 is the rest of the
  # current_block line: the author's line is that line plus the body line less one. A lambda the
  # author applies inside the body reports its own lines, so walk out to the body's frame.
  for {set level 0} {$level > -64} {incr level -1} {
   if {[catch {interp invokehidden rt info frame $level} frame]} { break }
   if {[dict get $frame type] eq {proc} && [dict exists $frame lambda] && [dict get $frame lambda] eq $cur_lambda} {
    return [list $active_file [expr {$cur_base + [dict get $frame line] - 1}]]
   }
  }
 }
 set line 0
 catch { set line [dict get [interp invokehidden rt info frame 0] line] }
 return [list $active_file $line]
}
proc failure_clause {id property value source} {
 global registry
 lassign [object $id] kind path
 if {[sets_is $id]} { set path [sets_label $id] }
 lassign $source file line
 set type [lindex [dict get $registry $property] 1]
 set fields [list $path $kind $property $type $file $line 0]
 if {$type in {cells pins pin_pairs}} {
  foreach member $value { lappend fields [lindex [object $member] 1] }
 } elseif {$type in {alternatives elements planes position position_nm orientation placement ratio}} { lappend fields {*}$value } else { lappend fields $value }
 return $fields
}
proc conflict_clauses {key value} {
 global assignments hard_clauses clause_origins
 lassign $key id property
 set records [list [dict get $assignments $key]]
 if {[dict exists $hard_clauses $key]} { set records [dict get $hard_clauses $key] }
 set result {}
 foreach record $records {
  lassign $record previous source
  set origins [list $source]
  if {[dict exists $clause_origins [list $key $previous]]} { set origins [dict get $clause_origins [list $key $previous]] }
  foreach source $origins { lappend result [failure_clause $id $property $previous $source] }
 }
 lappend result [failure_clause $id $property $value [origin]]
 return $result
}
proc fail {message {code INVALID_CONSTRAINT} {clauses {}}} {
 global constraint_failures constraint_failure_codes active_operation
 lassign [origin] file line
 set diagnostic "$file:$line: $message"
 set index [llength $constraint_failures]
 lappend constraint_failures $diagnostic
 lappend constraint_failure_codes $code
 emit [list F $index $code $file $line $message {*}$active_operation]
 foreach clause $clauses { emit [list C $index {*}$clause] }
 return -code error -errorcode [list RACKTWIN $code] $diagnostic
}
# The catch around the host's `source` call reports -errorline 1 (the line of
# that call). The author's line is the frame of the sourced snapshot file in
# -errorinfo; the safe child cannot source any other file. -errorinfo opens
# with the author's message and quotes the failing command, and both may spell
# a file frame, so only a frame line that names the snapshot path, after the
# message, is read.
#
# XIAO w3: the file frame names the innermost command Tcl tracked a line for.
# A body frame inside it ("foreach" body line N) moves N-1 lines further. A
# body Tcl compiles whole (a `for` body with a syntax error) has no frame, so
# the failing command -errorinfo quotes first (at most 150 bytes, then "...")
# is found in the snapshot from that line on. A procedure frame stops the walk:
# a procedure body is defined elsewhere, so the line stays at its call.
proc author_line {path result options} {
 set info [dict get $options -errorinfo]
 if {[string first $result $info] == 0} { set info [string range $info [string length $result] end] }
 set frame "\n    (file \"$path\" line "
 set at [string first $frame $info]
 if {$at < 0 || ![regexp {^([0-9]+)\)} [string range $info [expr {$at + [string length $frame]}] end] -> line]} { return [dict get $options -errorline] }
 set inner [string range $info 0 [expr {$at - 1}]]
 foreach text [lreverse [split $inner \n]] {
  if {[string match {    (procedure *} $text]} { return $line }
  if {[regexp {^    \("[^"]+" [a-z ]+ line ([0-9]+)\)$} $text -> offset] && $offset > 0} { incr line [expr {$offset - 1}] }
 }
 set lead "\n    while executing\n\""
 if {[string first $lead $inner] != 0} { return $line }
 set command [string range $inner [string length $lead] end]
 set end [string first "\"\n    " $command]
 if {$end >= 0} { set command [string range $command 0 [expr {$end - 1}]] } elseif {[string index $command end] eq "\""} { set command [string range $command 0 end-1] }
 if {[string range $command end-2 end] eq {...}} { set command [string range $command 0 end-3] }
 if {[string trim $command] eq {}} { return $line }
 set channel [open $path r]
 fconfigure $channel -encoding utf-8
 set text [read $channel]
 close $channel
 set start 0
 for {set n 1} {$n < $line} {incr n} {
  set start [string first \n $text $start]
  if {$start < 0} { return $line }
  incr start
 }
 set found [string first $command $text $start]
 if {$found < 0} { return $line }
 return [expr {$line + [regexp -all \n [string range $text $start [expr {$found - 1}]]]}]
}
proc classified_failure {code} {
 global constraint_failure_codes
 # Author code cannot mint a failure class by forging Tcl -errorcode. Only
 # trusted engine commands append these host-interpreter records.
 # The child's command budget is a resource limit. Confirm it with the hidden,
 # author-inaccessible command counter rather than the forgeable -errorcode.
 if {[lrange $code 0 1] eq {TCL LIMIT}} {
  set limit [interp limit rt command -value]
  interp limit rt command -value {}
  if {$limit ne {} && [interp invokehidden rt info cmdcount] >= $limit} { return RESOURCE_LIMIT }
 }
 if {[lindex $code 0] ne {RACKTWIN} || [llength $constraint_failure_codes] == 0} { return INVALID_CONSTRAINT }
 if {[lindex $constraint_failure_codes 0] eq {UNCOMPOSED}} { return UNCOMPOSED }
 set result MISSING_REQUIRED_TARGET
 foreach failure $constraint_failure_codes {
  if {$failure ni {MISSING_REQUIRED_TARGET HARD_CONFLICT}} { return INVALID_CONSTRAINT }
  if {$failure eq {HARD_CONFLICT}} { set result HARD_CONFLICT }
 }
 return $result
}
# A domain created inside a current_block body belongs to that block: it is named by its local name
# here and `<scope path>:<local name>` once the block is placed. It is invisible outside the block.
proc create_block_domain {name} {
 global cur_term bdom bdom_names
 if {[string first : $name] >= 0} { fail "network domain name $name in current_block cannot contain ':' (it separates the scope path from the local name)" }
 if {[info exists bdom($cur_term,$name)]} { fail "duplicate network domain $name" }
 lassign [origin] file line
 set bdom($cur_term,$name) [list $file $line]
 lappend bdom_names($cur_term) $name
 emit [list SD $cur_term $name $file $line]
 return [list [bobj_id $cur_term domain $name]]
}
proc create_network_domain {name} {
 global object_count registry query_paths query_bases cur_term
 if {![dict exists $registry RT_REACHABILITY_TERMINALS]} { fail "network domains have no registered native enforcer" }
 if {[string trim $name] eq {}} { fail "empty network domain name" }
 if {$cur_term >= 0} { return [create_block_domain $name] }
 if {[llength [query domain $name]] != 0} { fail "duplicate network domain $name" }
 set id d$object_count
 if {![dict exists $query_bases domain]} { dict set query_bases domain $object_count }
 dict lappend query_paths domain $name
 incr object_count
 lassign [origin] file line
 emit [list D $name $file $line]
 return [list $id]
}
# Interned author-visible object of a dynamic kind; the same kind and path always give one id.
proc dyn_object {kind path} {
 global dyn_count dyn dyn_ids dyn_paths
 set key [list $kind $path]
 if {[dict exists $dyn_ids $key]} { return [dict get $dyn_ids $key] }
 set id x$dyn_count
 incr dyn_count
 dict set dyn $id $key
 dict set dyn_ids $key $id
 dict lappend dyn_paths $kind $path
 return $id
}
proc create_named {kind record name} {
 global dyn_ids cur_term
 if {$cur_term >= 0} {
  fail "create_$kind is not supported inside current_block yet (isolation is step 7)"
 }
 if {[string trim $name] eq {}} { fail "empty $kind name" }
 if {[dict exists $dyn_ids [list $kind $name]]} { fail "duplicate $kind $name" }
 set id [dyn_object $kind $name]
 lassign [origin] file line
 emit [list $record $name $file $line]
 return [list $id]
}
proc create_plane {name} { create_named plane P $name }
proc create_contract {name} { create_named contract K $name }
proc create_wiring_rule {name} { create_named wiring_rule W $name }
proc match_mode {args} {
 set mode exact
 if {[llength $args] == 2 && [lindex $args 0] in {-glob -regexp}} { set mode [string range [lindex $args 0] 1 end]; set args [lrange $args 1 end] }
 if {[llength $args] != 1} { fail "expected one selector or -glob/-regexp selector" }
 return [list $mode [lindex $args 0]]
}
proc query_dyn {kind args} {
 global dyn_paths dyn_ids
 lassign [match_mode {*}$args] mode selector
 set result {}
 if {$mode eq {exact}} {
  if {[dict exists $dyn_ids [list $kind $selector]]} { lappend result [dict get $dyn_ids [list $kind $selector]] }
  return $result
 }
 if {![dict exists $dyn_paths $kind]} { return {} }
 foreach path [dict get $dyn_paths $kind] {
  if {$mode eq {glob} ? [string match $selector $path] : [regexp -- $selector $path]} { lappend result [dict get $dyn_ids [list $kind $path]] }
 }
 return $result
}
# Paths of the cells a cell selector (exact, -glob or -regexp) names.
proc cell_paths {args} {
 set paths {}
 foreach id [query cell {*}$args] {
  # A set stands for its members, in flat order: lanes, cables and crossbars are made of them.
  if {[sets_is $id]} {
   foreach member [sets_members $id] { lappend paths [lindex [object $member] 1] }
  } else { lappend paths [lindex [object $id] 1] }
 }
 return $paths
}
# A typed member must retain the scope of the cell that selected it.
proc element_handle {kind path} {
 global cur_term
 if {$cur_term >= 0} { return [bobj_id $cur_term $kind $path] }
 return [dyn_object $kind $path]
}
proc get_cables {args} {
 set assembly 0
 if {[lindex $args 0] eq {-assembly}} { set assembly 1; set args [lrange $args 1 end] }
 if {!$assembly} { return [query cell {*}$args] }
 set result {}
 foreach path [cell_paths {*}$args] { lappend result [element_handle assembly $path] }
 return $result
}
proc get_crossbars {args} {
 set result {}
 foreach path [cell_paths {*}$args] { lappend result [element_handle crossbar $path] }
 return $result
}
proc get_lanes {args} {
 set indices *
 set at [lsearch -exact $args -index]
 if {$at >= 0} {
  if {$at + 1 >= [llength $args]} { fail "-index requires a lane index" }
  set indices [lrange $args [expr {$at + 1}] end]
  set args [lrange $args 0 [expr {$at - 1}]]
  foreach index $indices { if {![string is integer -strict $index] || $index < 0} { fail "-index requires nonnegative lane indices, got $index" } }
 }
 set result {}
 foreach path [cell_paths {*}$args] {
  foreach index $indices {
   lappend result [element_handle lane $path#$index]
  }
 }
 return $result
}
# Interned handle of an object of a block: one per (term, kind, relative path).
proc bobj_id {term kind path} {
 global bobj_count bobj_info bobj_term bobj_key
 set key [list $term $kind $path]
 if {[info exists bobj_key($key)]} { return $bobj_key($key) }
 set id b$bobj_count
 incr bobj_count
 set bobj_info($id) [list $kind $path]
 set bobj_term($id) $term
 set bobj_key($key) $id
 return $id
}
# The term a chain of own cells reaches from `term`, or -1. At each term the first own cell that
# matches at a "/" boundary is entered, then the whole remainder is tried as one cell: the rule of
# build::constraints::resolve, which the Rust build uses on the same block tree.
proc blk_term_of {term path} {
 global blk_cells
 while {$path ne {}} {
  set cells $blk_cells($term)
  set next -1
  set at 0
  while {[set slash [string first / $path $at]] >= 0} {
   set head [string range $path 0 [expr {$slash-1}]]
   if {[dict exists $cells $head]} {
    set next [dict get $cells $head]
    set path [string range $path [expr {$slash+1}] end]
    break
   }
   set at [expr {$slash+1}]
  }
  if {$next >= 0} { set term $next; continue }
  if {[dict exists $cells $path]} { return [dict get $cells $path] }
  return -1
 }
 return $term
}
# Whether `path` is a bus of `members`, or `<bus>[<i>]` with i inside the bus's declared range
# (offset .. offset+width-1, whichever way the range runs). The index must be written as the
# inventory writes it: no sign but a minus, no leading zero.
proc blk_member {members path} {
 if {[dict exists $members $path]} { return 1 }
 if {[string index $path end] ne {]}} { return 0 }
 set open [string last {[} $path]
 if {$open <= 0} { return 0 }
 set text [string range $path [expr {$open+1}] end-1]
 if {![regexp {^(0|-?[1-9][0-9]*)$} $text]} { return 0 }
 set base [string range $path 0 [expr {$open-1}]]
 if {![dict exists $members $base]} { return 0 }
 lassign [dict get $members $base] width offset upto
 return [expr {$text >= $offset && $text - $offset < $width}]
}
# The text every match of a pattern must start with, so that a bus whose bits cannot match is not
# enumerated. A glob is anchored and its literal text stops at its first metacharacter. A regexp is
# unanchored unless it starts with `^`; an alternation or a quantifier on the last literal character
# ends the prefix before it.
proc blk_literal_prefix {mode selector} {
 if {$mode eq {glob}} {
  regexp {^[^*?\[\]\\]*} $selector prefix
  return $prefix
 }
 if {[string index $selector 0] ne {^}} { return {} }
 set rest [string range $selector 1 end]
 if {[string first | $rest] >= 0} { return {} }
 regexp {^[^.\[\]()*+?{}|\\^$]*} $rest prefix
 if {[string index $rest [string length $prefix]] in {* + ? \{}} { set prefix [string range $prefix 0 end-1] }
 return $prefix
}
# Whether the bits `bus[i]` of a bus can match a pattern whose literal prefix is `prefix`.
proc blk_bits_may_match {bus prefix} {
 if {$prefix eq {} || [string first $prefix $bus] == 0} { return 1 }
 set len [string length $bus]
 return [expr {[string first $bus $prefix] == 0 && [string index $prefix $len] eq {[}}]
}
# The members of a bus dict that a -glob or -regexp selector matches, in sorted order: bus names, and
# the bits of every bus that can match, enumerated now and bounded per query by blk_pattern_limit.
proc blk_pattern_members {members mode selector} {
 global blk_pattern_limit
 set result [lsearch -all -inline -$mode [dict keys $members] $selector]
 set prefix [blk_literal_prefix $mode $selector]
 set remaining $blk_pattern_limit
 set bits 0
 dict for {bus record} $members {
  lassign $record width offset upto
  if {$width == 0 || ![blk_bits_may_match $bus $prefix]} { continue }
  if {$width > $remaining} {
   fail "the pattern $selector would enumerate the $width bits of $bus, over the budget of $blk_pattern_limit bits for one query (resource budget constraint_pattern_bits); select by exact name and index, for example $bus\[$offset\]"
  }
  incr remaining -$width
  set last [expr {$offset+$width-1}]
  for {set i $offset} {$i <= $last} {incr i} {
   set name "$bus\[$i\]"
   if {$mode eq {glob} ? [string match $selector $name] : [regexp -- $selector $name]} { lappend result $name; set bits 1 }
  }
 }
 if {$bits} { set result [lsort -unique $result] }
 return $result
}
# Whether a relative path names an object of `kind` at or below `term`: the path is tried as an own
# object first, then the first own cell that matches at a "/" boundary is entered.
proc blk_find {kind term path} {
 global blk_cells blk_pins blk_nets blk_ports
 while 1 {
  switch -- $kind {
   cell { if {[dict exists $blk_cells($term) $path]} { return 1 } }
   pin { if {[blk_member $blk_pins($term) $path]} { return 1 } }
   net { if {[blk_member $blk_nets($term) $path]} { return 1 } }
   port { return [blk_member $blk_ports($term) $path] }
  }
  set cells $blk_cells($term)
  set next -1
  set at 0
  while {[set slash [string first / $path $at]] >= 0} {
   set head [string range $path 0 [expr {$slash-1}]]
   if {[dict exists $cells $head]} {
    set next [dict get $cells $head]
    set path [string range $path [expr {$slash+1}] end]
    break
   }
   set at [expr {$slash+1}]
  }
  if {$next < 0} { return 0 }
  set term $next
 }
}
# Selectors inside a current_block body. An exact selector names an object at any depth below the
# block. -glob and -regexp match the block's own level only (its cells by rendered relative path,
# the pins of those cells, its own nets): the SDC convention for patterns without -hierarchical.
proc bquery {kind args} {
 global cur_term blk_cells blk_pins blk_nets blk_ports
 lassign [match_mode {*}$args] mode selector
 if {$kind eq {domain}} { return [bquery_domain $mode $selector] }
 if {$mode eq {exact}} {
  if {[blk_find $kind $cur_term $selector]} { return [list [bobj_id $cur_term $kind $selector]] }
  if {![catch {llength $selector} width] && $width > 1} {
   fail {expected one exact selector, not a list of paths; use foreach path $paths with concat of individual get_* results}
  }
  return {}
 }
 switch -- $kind {
  cell { set matched [lsearch -all -inline -$mode [dict keys $blk_cells($cur_term)] $selector] }
  pin { set matched [blk_pattern_members $blk_pins($cur_term) $mode $selector] }
  net { set matched [blk_pattern_members $blk_nets($cur_term) $mode $selector] }
  port { set matched [blk_pattern_members $blk_ports($cur_term) $mode $selector] }
 }
 set result {}
 foreach path $matched { lappend result [bobj_id $cur_term $kind $path] }
 return $result
}
# A plain name is a domain of the block; `<relative cell path>:<name>` is a domain of a scope below:
# the cell path is walked now (a path that names no cell is an empty collection), and the domain is a
# reference checked after every body has run (`check_domain_references`), so blocks may be written in
# any order and a misspelled or missing domain is an error at the line of the reference. Patterns see
# the block's own domains.
proc bquery_domain {mode selector} {
 global cur_term bdom bdom_names pending_refs
 if {$mode ne {exact}} {
  if {![info exists bdom_names($cur_term)]} { return {} }
  set result {}
  foreach name [lsearch -all -inline -$mode $bdom_names($cur_term) $selector] { lappend result [bobj_id $cur_term domain $name] }
  return $result
 }
 set colon [string last : $selector]
 if {$colon <= 0} {
  set name [string range $selector [expr {$colon + 1}] end]
  if {[info exists bdom($cur_term,$name)]} { return [list [bobj_id $cur_term domain $name]] }
  return {}
 }
 set child [blk_term_of $cur_term [string range $selector 0 [expr {$colon - 1}]]]
 if {$child < 0} { return {} }
 lassign [origin] file line
 lappend pending_refs [list $child [string range $selector [expr {$colon + 1}] end] $selector $file $line]
 return [list [bobj_id $cur_term domain $selector]]
}
# After every body has run: each `<cell>:<name>` reference must name a domain its child term declares.
proc check_domain_references {} {
 global pending_refs bdom forced_origin blk_label
 foreach ref $pending_refs {
  lassign $ref child name selector file line
  if {![info exists bdom($child,$name)]} {
   set forced_origin [list $file $line]
   catch {fail "network domain $name is not declared in the scope of $selector (block $blk_label($child)); a domain reference must name a domain created in current_block of that scope"}
   set forced_origin {}
  }
 }
}
# Inside a body only the block's own objects are usable; outside, a block's objects are not.
proc check_handle_scope {id what} {
 global cur_term bobj_info bobj_term
 set block [info exists bobj_info($id)]
 if {$cur_term >= 0} {
  if {!$block} { fail "$what must be an object of the current_block body, not a root object" }
  if {$bobj_term($id) != $cur_term} { fail "$what belongs to another current_block body" }
 } elseif {$block} { fail "$what is an object of a current_block body and cannot be used outside it" }
}
# The host side of `current_block <module> <body>`: the body runs once per term of the module, in a
# fresh variable scope, and its commands resolve against that term. With no arguments inside a body
# it names the block itself (valid only as a cell-reference value).
proc current_block {args} {
 global cur_term cur_lambda cur_base blk_terms blk_by_module blk_declared blk_cells bodies_run
 if {[llength $args] == 0} {
  if {$cur_term < 0} { fail {current_block without arguments names the block itself and is valid only inside a current_block body} }
  return [list [bobj_id $cur_term cell {}]]
 }
 if {[llength $args] != 2} { fail {usage: current_block module body} }
 if {$cur_term >= 0} { fail {current_block cannot be nested} }
 if {$blk_terms == 0} { fail {current_block needs the design's block structure, which the caller of this evaluation did not supply} }
 lassign $args module body
 if {![dict exists $blk_by_module $module]} {
  if {![dict exists $blk_declared $module]} { fail "unknown module $module for current_block" }
  # Declared but not placed in this elaboration (a generate branch not taken): no term, no run.
  return {}
 }
 set terms {}
 foreach term [dict get $blk_by_module $module] { if {[dict size $blk_cells($term)] > 0} { lappend terms $term } }
 if {[llength $terms] == 0} { fail "module $module is a leaf part with no cells; current_block needs a module with cells" }
 lassign [origin] file base
 set lambda [list {} $body]
 foreach term $terms {
  set cur_term $term
  set cur_lambda $lambda
  set cur_base $base
  incr bodies_run
  set code [catch {rt eval [list apply $lambda]} result options]
  set cur_term -1
  set cur_lambda {}
  if {$code} { block_failure $result $options $base }
 }
 return {}
}
# Re-raise a failure of a body. Errors the host already recorded and the command budget pass
# unchanged; any other Tcl error is recorded at the author's line inside the body.
proc block_failure {result options base} {
 global forced_origin active_file
 set code [dict get $options -errorcode]
 if {[lindex $code 0] eq {RACKTWIN} || [lrange $code 0 1] eq {TCL LIMIT}} { return -options $options $result }
 # -errorline names a line of the innermost control body; the lambda frame of -errorinfo holds the
 # line of the failing command in the body (the outermost lambda frame is the body itself).
 set line 1
 set frames [regexp -all -inline {\(lambda term ".*?" line ([0-9]+)\)} [dict get $options -errorinfo]]
 if {[llength $frames] > 0} { set line [lindex $frames end] }
 set forced_origin [list $active_file [expr {$base + $line - 1}]]
 catch {fail $result} failed failure_options
 set forced_origin {}
 return -options $failure_options $failed
}
proc query {kind args} {
 global input_object_count query_paths query_bases query_binary cur_term host_queries
 if {$cur_term >= 0} { return [bquery $kind {*}$args] }
 set mode exact
 if {[llength $args] == 2 && [lindex $args 0] in {-glob -regexp}} { set mode [string range [lindex $args 0] 1 end]; set args [lrange $args 1 end] }
 if {[llength $args] != 1} { fail "expected one selector or -glob/-regexp selector" }
 set selector [lindex $args 0]
 if {[regexp {set#[0-9]+} $selector]} { fail "a set handle is a collection, not a selector: it cannot be written into text" }
 if {$host_queries && $kind in {cell port pin net}} {
  if {$mode eq {exact}} {
   # An exact path is walked down the block tables the evaluator already holds, as in a
   # current_block body: no round trip over the query channel per item (RT-ARCH-1009).
   global blk_top
   if {[blk_find $kind $blk_top $selector]} { return [list [root_obj $kind $selector]] }
   if {![catch {llength $selector} width] && $width > 1} {
    fail {expected one exact selector, not a list of paths; use foreach path $paths with concat of individual get_* results}
   }
   return {}
  }
  # A pattern is answered by the host over the block structure; the evaluator holds handles and counts only.
  return [sets_result $kind $mode $selector]
 }
 set paths {}
 if {[dict exists $query_paths $kind]} { set paths [dict get $query_paths $kind] }
 if {$mode eq {exact}} {
  # The trusted Rust walk marks only all-printable-ASCII kinds as binary
  # searchable. Other kinds retain exact native equality across Tcl versions.
  # Domains append in authored order and therefore always use linear lookup.
  if {$kind ne {domain} && [dict exists $query_binary $kind] && [dict get $query_binary $kind]} {
   set indices [lsearch -sorted -ascii $paths $selector]
  } else { set indices [lsearch -exact $paths $selector] }
  if {$indices == -1} {
   # Try literal lookup first: escaped identifiers may contain spaces. A
   # missing single path still means an empty collection, as before.
   if {![catch {llength $selector} width] && $width > 1} {
    fail {expected one exact selector, not a list of paths; use foreach path $paths with concat of individual get_* results}
   }
   return {}
  }
 } else {
  if {[llength $paths] == 0} { return {} }
  set result {}
  set base [dict get $query_bases $kind]
  # Regex/glob conversion can attach a Unicode representation to every searched
  # Tcl object. Search fresh bounded list elements instead of retaining those
  # caches on the complete shared inventory. Appended list whitespace preserves
  # values while forcing serialization and a fresh parse of each temporary chunk.
  for {set offset 0} {$offset < [llength $paths]} {incr offset 4096} {
   set chunk [lrange $paths $offset [expr {$offset+4095}]]
   append chunk { }
   foreach index [lsearch -all -$mode $chunk $selector] {
    set ordinal [expr {$base+$offset+$index}]
    if {$ordinal < $input_object_count} { lappend result o$ordinal } else { lappend result d$ordinal }
   }
   unset chunk
  }
  return $result
 }
 set result {}
 foreach index $indices {
  set ordinal [expr {[dict get $query_bases $kind]+$index}]
  if {$ordinal < $input_object_count} { lappend result o$ordinal } else { lappend result d$ordinal }
 }
 return $result
}
proc property_info {property targets} {
 global registry bobj_info cur_term blk_top
 if {![dict exists $registry $property]} { fail "unsupported property $property (no registered native enforcer)" }
 if {[llength $targets] == 0} { fail "property $property requires at least one target" MISSING_REQUIRED_TARGET }
 lassign [dict get $registry $property] kinds type singleton
 if {$singleton && [llength $targets] != 1} { fail "property $property requires exactly one target" }
 foreach target $targets {
  if {![object_exists $target]} { fail "invalid constraint collection handle $target" }
  lassign [object $target] kind path
  # A scoped list contributes elements to a root plane. A derived domain
  # is still a scalar reference and only the top shares root domain addresses.
  if {!($kind eq {plane} && ![info exists bobj_info($target)] &&
      ($property eq {RT_PLANE_ELEMENTS} || ($property eq {RT_PLANE_FROM_DOMAIN} && $cur_term == $blk_top)))} {
   check_handle_scope $target "a target of $property"
  }
  if {[info exists bobj_info($target)] && $kind eq {cell} && $path eq {}} { fail "current_block (the block itself) can only be a cell-reference value, not a target of $property" }
  if {[info exists bobj_info($target)] && $kind eq {domain} && [string first : $path] >= 0} { fail "the domain $path belongs to a scope below the block; it can be included in a domain of the block but is not a target of $property" }
  if {$kind ni $kinds} { fail "property $property does not apply to $kind $path" }
 }
 return $type
}
proc normalize {property type value} {
 # A set handle stands for its members; it may be a target or a member of a reference list only.
 if {$type ni {cells pins pin_pairs elements planes domain} && [regexp {set#[0-9]+} $value]} {
  fail "$property was given a set handle as text; a collection cannot be written into a value"
 }
 switch -- $type {
  unsigned - nonnegative {
   if {![regexp {^[0-9]+$} $value]} { fail "$property requires a positive integer" }
   # scan is not sufficient: it silently saturates overflowing integers.
   set value [string trimleft $value 0]
   if {$value eq {}} { set value 0 }
   set minimum [expr {$type eq {nonnegative} ? 0 : 1}]
   if {$value < $minimum || $value > 18446744073709551615} { fail "$property requires an integer in $minimum..18446744073709551615" }
  }
  ratio {
   if {[llength $value] != 2} { fail "$property requires numerator and denominator" }
   lassign $value numerator denominator
   set numerator [normalize $property unsigned $numerator]
   set denominator [normalize $property unsigned $denominator]
   set a $numerator; set b $denominator
   while {$b != 0} { set remainder [expr {$a % $b}]; set a $b; set b $remainder }
   set value [list [expr {$numerator / $a}] [expr {$denominator / $a}]]
  }
  position {
   if {[llength $value] != 3} { fail "$property requires exactly three signed millimeter integers" }
   set normalized {}
   foreach coordinate $value {
    if {![regexp {^[+-]?[0-9]+$} $coordinate]} { fail "$property requires signed decimal millimeter integers" }
    set negative [string match {-*} $coordinate]
    set coordinate [string trimleft [string trimleft $coordinate {+-}] 0]
    if {$coordinate eq {}} { set coordinate 0 }
    if {$coordinate > 4503599627370495} { fail "$property coordinate outside exact millimeter projection range" }
    if {$negative} { set coordinate [expr {-$coordinate}] }
    lappend normalized $coordinate
   }
   set value $normalized
  }
  position_nm {
   # Exact decimal millimeters to integer nanometers (RT-ARCH-797); never rounds.
   if {[llength $value] != 3} { fail "$property requires exactly three signed decimal millimeter values" }
   set normalized {}
   foreach coordinate $value {
    if {![regexp {^([+-]?)([0-9]+)(?:\.([0-9]+))?$} $coordinate -> sign whole fraction]} { fail "$property requires signed decimal millimeters, got $coordinate" }
    set fraction [string trimright $fraction 0]
    if {[string length $fraction] > 6} { fail "$property coordinate $coordinate mm is finer than one nanometer" }
    set nm [string trimleft "$whole[string range "${fraction}000000" 0 5]" 0]
    if {$nm eq {}} { set nm 0 }
    if {[string length $nm] > 16 || $nm > 4503599627370495} { fail "$property coordinate $coordinate mm outside exact nanometer projection range" }
    if {$sign eq {-}} { set nm [expr {-$nm}] }
    lappend normalized $nm
   }
   set value $normalized
  }
  orientation {
   # {x {c c c} y {c c c}}: where the cell's own +x and +y axes point, in the frame of the block
   # (RT-ARCH-820 stage a). A component is an integer n or a pair {a b} meaning a + b*phi (phi the
   # golden ratio). Out: twelve integers, a and b of each component of x and then of y. Orthogonality
   # is the engine's exact check; nothing here rounds.
   if {[llength $value] != 4 || [lindex $value 0] ne {x} || [lindex $value 2] ne {y}} { fail "$property requires {x {c c c} y {c c c}}, the directions of the cell's +x and +y axes" }
   set normalized {}
   foreach {name vector} [list x [lindex $value 1] y [lindex $value 3]] {
    if {[llength $vector] != 3} { fail "$property $name requires exactly three components, got [llength $vector]" }
    foreach component $vector {
     if {[llength $component] == 1} { set pair [list $component 0] } elseif {[llength $component] == 2} { set pair $component } else { fail "$property $name component {$component} is neither an integer nor a pair {a b} meaning a + b*phi" }
     foreach coordinate $pair {
      if {![regexp {^[+-]?[0-9]+$} $coordinate]} { fail "$property requires signed decimal integers or pairs of them, got $coordinate" }
      set negative [string match {-*} $coordinate]
      set coordinate [string trimleft [string trimleft $coordinate {+-}] 0]
      if {$coordinate eq {}} { set coordinate 0 }
      if {$coordinate > 1048576} { fail "$property component $coordinate is outside -1048576..1048576" }
      if {$negative} { set coordinate [expr {-$coordinate}] }
      lappend normalized $coordinate
     }
    }
   }
   set value $normalized
  }
  angle_udeg {
   # Exact decimal degrees to integer micro-degrees (RT-ARCH-814 step 4b.3c); never rounds. A turn is
   # authored within one full turn either way, and the engine reduces it modulo 360 degrees.
   if {![regexp {^([+-]?)([0-9]+)(?:\.([0-9]+))?$} $value -> sign whole fraction]} { fail "$property requires signed decimal degrees, got $value" }
   set fraction [string trimright $fraction 0]
   if {[string length $fraction] > 6} { fail "$property $value is finer than one micro-degree (six fraction digits)" }
   set scaled [string trimleft "$whole[string range "${fraction}000000" 0 5]" 0]
   if {$scaled eq {}} { set scaled 0 }
   if {[string length $scaled] > 9 || $scaled > 360000000} { fail "$property $value is outside -360..360 degrees" }
   if {$sign eq {-}} { set scaled [expr {-$scaled}] }
   set value $scaled
  }
  placement {
   # {x_mm y_mm rotation_deg side} to {x_nm y_nm rotation_udeg side} (RT-ARCH-812); never rounds.
   if {[llength $value] != 4} { fail "$property requires {x_mm y_mm rotation_deg side}, four values" }
   lassign $value x y rotation side
   set normalized {}
   foreach {name coordinate limit} [list x $x 4503599627370495 y $y 4503599627370495 rotation $rotation 360000000] {
    if {![regexp {^([+-]?)([0-9]+)(?:\.([0-9]+))?$} $coordinate -> sign whole fraction]} { fail "$property requires a signed decimal $name, got $coordinate" }
    set fraction [string trimright $fraction 0]
    if {[string length $fraction] > 6} { fail "$property $name $coordinate is finer than the exact unit (six fraction digits)" }
    set scaled [string trimleft "$whole[string range "${fraction}000000" 0 5]" 0]
    if {$scaled eq {}} { set scaled 0 }
    if {[string length $scaled] > 16 || $scaled > $limit} { fail "$property $name $coordinate is outside the allowed range" }
    if {$sign eq {-}} { set scaled [expr {-$scaled}] }
    lappend normalized $scaled
   }
   if {$side ni {top bottom}} { fail "$property side must be top or bottom, got $side" }
   set value [list {*}$normalized $side]
  }
  cells - pins {
   global cur_term
   set member_kind [expr {$type eq {cells} ? {cell} : {pin}}]
   if {[llength $value] == 0} { fail "$property requires a nonempty $member_kind collection" MISSING_REQUIRED_TARGET }
   set by_path [dict create]
   set by_domain [dict create]
   foreach id $value {
    if {![object_exists $id]} { fail "$property requires typed $member_kind references" }
    check_handle_scope $id "a member of $property"
    set member [object $id]
    if {$cur_term >= 0 && $property eq {RT_REACHABILITY_TERMINALS} && [lindex $member 0] eq {domain}} {
     # A domain of a scope below the block is included: its members join this domain's.
     set path [lindex $member 1]
     if {[string first : $path] < 0} { fail "RT_REACHABILITY_TERMINALS can include only a domain of a scope below the block, not the block's own domain $path" }
     if {[dict exists $by_domain $path]} { fail "$property contains duplicate member $path" }
     dict set by_domain $path $id
     continue
    }
    if {[lindex $member 0] ne $member_kind} { fail "$property requires typed $member_kind references" }
    set path [lindex $member 1]
    if {[dict exists $by_path $path]} { fail "$property contains duplicate member $path" }
    dict set by_path $path $id
   }
   set value {}
   foreach path [lsort -ascii [dict keys $by_path]] { lappend value [dict get $by_path $path] }
   foreach path [lsort -ascii [dict keys $by_domain]] { lappend value [dict get $by_domain $path] }
  }
  pin_pairs {
   # Alternating from and to pins, kept in authored order: the pairing is the value.
   set ids {}
   foreach item $value {
    if {[sets_total $item] != 1} { fail "$property requires single-pin collections, got [sets_total $item] pins in one element" }
    lappend ids [lindex $item 0]
   }
   if {[llength $ids] == 0 || [llength $ids] % 2 != 0} { fail "$property requires an even, nonempty list of single-pin collections (from to from to ...)" MISSING_REQUIRED_TARGET }
   foreach id $ids {
    if {![object_exists $id] || [lindex [object $id] 0] ne {pin}} { fail "$property requires typed pin references" }
   }
   set value $ids
  }
  text { if {$value eq {}} { fail "$property requires nonempty text" } }
  domain {
   if {[llength $value] != 1 || ![object_exists [lindex $value 0]] || [lindex [object [lindex $value 0]] 0] ne {domain}} { fail "$property requires exactly one network domain" MISSING_REQUIRED_TARGET }
   check_handle_scope [lindex $value 0] "a member of $property"
   set value [lindex [object [lindex $value 0]] 1]
  }
  planes {
   if {[llength $value] == 0} { fail "$property requires a nonempty plane collection" MISSING_REQUIRED_TARGET }
   set names {}
   foreach id $value {
    if {![object_exists $id] || [lindex [object $id] 0] ne {plane}} { fail "$property requires typed plane references" }
    set name [lindex [object $id] 1]
    if {$name in $names} { fail "$property contains duplicate plane $name" }
    lappend names $name
   }
   set value [lsort -ascii $names]
  }
  elements {
   if {[llength $value] == 0} { fail "$property requires a nonempty element collection" MISSING_REQUIRED_TARGET }
   set members {}
   foreach id [sets_flatten $value] {
    if {![object_exists $id]} { fail "$property requires typed element references" }
    if {$property eq {RT_PLANE_ELEMENTS}} { check_handle_scope $id "a member of $property" }
    lassign [object $id] kind path
    if {$kind ni {cell assembly lane crossbar}} { fail "$property does not accept $kind $path" }
    set member $kind:$path
    if {$member ni $members} { lappend members $member }
   }
   set value [lsort -ascii $members]
  }
  alternatives {
   if {[llength $value] == 0} { fail "$property requires nonempty alternatives" }
   set seen [dict create]
   foreach item $value {
    if {$item eq {} || [dict exists $seen $item]} { fail "$property requires distinct nonempty alternatives" }
    dict set seen $item 1
   }
   set value [list {*}$value]
   # Hard allowed sets are unordered: a reordered restatement is the same set.
   # Rack U positions sort numerically; a non-integer member keeps ASCII order
   # and is reported by the typed rack-U check.
   if {$property eq {RT_ALLOWED_RACK_U}} {
    set integers 1
    foreach item $value { if {![string is integer -strict $item]} { set integers 0 } }
    if {$integers} { set value [lsort -integer $value] } else { set value [lsort -ascii $value] }
   } elseif {$property in {RT_ALLOWED_CABLE_STOCK RT_ALLOWED_DEVICES}} { set value [lsort -ascii $value] }
  }
 }
 return $value
}
# Keep assignments to one root plane distinct by the term that owns the
# relative selectors. Only the top can use the root assignment directly.
proc property_target {property target} {
 global cur_term blk_top
 if {$property eq {RT_PLANE_ELEMENTS} && $cur_term >= 0 && $cur_term != $blk_top} {
  return [bobj_id $cur_term plane [lindex [object $target] 1]]
 }
 return $target
}
proc assign_property {property value targets} {
 global assignments facts defaults configurable hard_clauses clause_origins cur_term binc
 set type [property_info $property $targets]
 set value [normalize $property $type $value]
 if {$cur_term >= 0 && $type eq {pins}} {
  # Only a domain includes domains, and a domain is included by at most one domain of the block.
  foreach id $value {
   if {[lindex [object $id] 0] ne {domain}} { continue }
   set reference [lindex [object $id] 1]
   foreach target $targets {
    if {[lindex [object $target] 0] ne {domain}} { fail "only a network domain can include network domains, not [lindex [object $target] 0] [lindex [object $target] 1]" }
    set owner [lindex [object $target] 1]
    if {[info exists binc($cur_term,$reference)] && $binc($cur_term,$reference) ne $owner} { fail "network domain $reference is already included by domain $binc($cur_term,$reference); a domain is included by at most one domain" }
    set binc($cur_term,$reference) $owner
   }
  }
 }
 foreach target $targets {
  # Handles of equal sets are one target; a set is named by its first member in the words.
  if {[sets_is $target]} { set path [sets_label $target]; set target [sets_canon $target] } else { set path [lindex [object $target] 1] }
  set key [list [property_target $property $target] $property]
  if {[dict exists $facts $key]} { fail "immutable fact $property on $path cannot be assigned" }
  if {[dict exists $defaults $key] && ![dict exists $configurable $key]} { fail "default $property on $path is not configurable" }
  if {[dict exists $assignments $key]} {
   lassign [dict get $assignments $key] old_value old_origin
   if {$property in {RT_ALLOWED_CABLE_STOCK RT_MAX_LENGTH_MM RT_MAX_POWER_MILLIWATTS RT_MAX_HOP_COUNT RT_MAX_LATENCY_PS RT_MAX_LATENCY_PATH_SPREAD_PS RT_MAX_LATENCY_PAIR_SPREAD_PS RT_MIN_RATE_BPS RT_MAX_OVERSUBSCRIPTION}} {
    if {$property eq {RT_ALLOWED_CABLE_STOCK}} {
     set intersection {}
     foreach candidate $old_value { if {$candidate in $value} { lappend intersection $candidate } }
     if {[llength $intersection] == 0} { fail "conflicting $property on $path: empty intersection of clauses [dict get $hard_clauses $key] and $value" HARD_CONFLICT [conflict_clauses $key $value] }
    } elseif {$property eq {RT_MAX_OVERSUBSCRIPTION}} {
     lassign $old_value an ad; lassign $value bn bd
     set intersection [expr {$an * $bd <= $bn * $ad ? $old_value : $value}]
    } elseif {$property eq {RT_MIN_RATE_BPS}} {
     set intersection [expr {max($old_value, $value)}]
    } else {
     # Upper bounds accumulate; they are not exact scalar assignments.
     set intersection [expr {min($old_value, $value)}]
    }
    set exists 0
    foreach clause [dict get $hard_clauses $key] { if {[lindex $clause 0] eq $value} {set exists 1} }
    if {!$exists} { dict lappend hard_clauses $key [list $value [origin]] }
    dict set assignments $key [list $intersection $old_origin]
   } elseif {$property in {RT_PLANE_ELEMENTS RT_CONTRACT_ALLOW_SHARED}} {
    # Cumulative: every assignment stays a clause, and the property reads as their union.
    set exists 0
    foreach clause [dict get $hard_clauses $key] { if {[lindex $clause 0] eq $value} { set exists 1 } }
    if {!$exists} { dict lappend hard_clauses $key [list $value [origin]] }
    dict set assignments $key [list [lsort -ascii -unique [concat $old_value $value]] $old_origin]
   } elseif {$old_value ne $value} { fail "conflicting $property on $path: $old_value from $old_origin versus $value" HARD_CONFLICT [conflict_clauses $key $value] }
  } else {
   dict set assignments $key [list $value [origin]]
   if {$property in {RT_ALLOWED_CABLE_STOCK RT_MAX_LENGTH_MM RT_MAX_POWER_MILLIWATTS RT_MAX_HOP_COUNT RT_MAX_LATENCY_PS RT_MAX_LATENCY_PATH_SPREAD_PS RT_MAX_LATENCY_PAIR_SPREAD_PS RT_MIN_RATE_BPS RT_MAX_OVERSUBSCRIPTION RT_PLANE_ELEMENTS RT_CONTRACT_ALLOW_SHARED}} { dict set hard_clauses $key [list [list $value [origin]]] }
  }
  set occurrence [origin]
  set occurrence_key [list $key $value]
  if {![dict exists $clause_origins $occurrence_key] || $occurrence ni [dict get $clause_origins $occurrence_key]} {
   dict lappend clause_origins $occurrence_key $occurrence
  }
 }
 return {}
}
proc read_property {property targets} {
 global assignments facts defaults
 property_info $property $targets
 if {[llength $targets] != 1 || [sets_is [lindex $targets 0]]} { fail "get_property requires exactly one target" }
 set key [list [property_target $property [lindex $targets 0]] $property]
 if {[dict exists $facts $key]} { return [dict get $facts $key] }
 if {[dict exists $assignments $key]} { return [lindex [dict get $assignments $key] 0] }
 if {[dict exists $defaults $key]} { return [dict get $defaults $key] }
 fail "missing property $property (unknown is not zero)"
}
# Taint the evaluation for every malformed engine operation, including errors
# raised by Tcl's list/regexp parser before a property-specific check can run.
proc guarded {command args} {
 global active_operation
 set previous_operation $active_operation
 set property {}; set kind {}; set selector {}
 if {$command in {assign_property read_property}} { set property [lindex $args 0] }
 if {$command in {query query_dyn}} { set kind [lindex $args 0]; set selector [lindex $args end] }
 if {$command in {get_cables get_lanes get_crossbars}} { set kind cell; set selector [lindex $args end] }
 if {$command in {create_plane create_contract}} { set kind [string range $command 7 end]; set selector [lindex $args 0] }
 if {$command eq {create_wiring_rule}} { set kind wiring_rule; set selector [lindex $args 0] }
 if {$command eq {create_network_domain}} { set kind domain; set selector [lindex $args 0] }
 set active_operation [list $command $property $kind $selector]
 if {[catch {uplevel #0 [list $command {*}$args]} result options]} {
  set code [dict get $options -errorcode]
  if {[lindex $code 0] eq {RACKTWIN} || [lrange $code 0 1] eq {TCL LIMIT}} { set active_operation $previous_operation; return -options $options $result }
  # fail emits a trusted record while the actual operation is still active.
  catch {fail $result} failed failure_options
  set active_operation $previous_operation
  return -options $failure_options $failed
 }
 set active_operation $previous_operation
 return $result
}
#@SETS@
interp create -safe rt
rt eval {rename ::tcl::mathfunc::rand {}; rename ::tcl::mathfunc::srand {}; unset tcl_platform tcl_interactive}
# Hide every command except deterministic, bounded list/control/expression operations.
set permitted {tailcall set unset append lappend incr list lassign lindex llength lrange lreplace linsert lset lsearch lsort lreverse concat join split dict array if switch for foreach while break continue return error catch expr string regexp regsub format scan binary subst eval apply global variable upvar uplevel}
foreach command [rt eval {info commands}] {
 if {$command ni $permitted} { interp hide rt $command }
}
interp alias rt get_cells {} guarded query cell
interp alias rt get_ports {} guarded query port
interp alias rt get_pins {} guarded query pin
interp alias rt get_nets {} guarded query net
interp alias rt get_domains {} guarded query domain
interp alias rt create_network_domain {} guarded create_network_domain
interp alias rt get_planes {} guarded query_dyn plane
interp alias rt get_contracts {} guarded query_dyn contract
interp alias rt create_plane {} guarded create_plane
interp alias rt create_contract {} guarded create_contract
interp alias rt get_wiring_rules {} guarded query_dyn wiring_rule
interp alias rt create_wiring_rule {} guarded create_wiring_rule
interp alias rt get_cables {} guarded get_cables
interp alias rt get_lanes {} guarded get_lanes
interp alias rt get_crossbars {} guarded get_crossbars
interp alias rt get_property {} guarded read_property
interp alias rt current_block {} guarded current_block
interp alias rt set_property {} guarded assign_property
# With a query channel the list commands of the author's interpreter see a set as its members. They
# are installed before any script runs: Tcl compiles llength and foreach inline into the command
# that holds them, so a later install would miss the command that makes the first set.
if {$host_queries} { sets_install rt }

# The final records of one evaluation: every effective obligation (with each of its source
# occurrences), then the statistics. Root obligations are `O`; those of a current_block body are
# `SO <term>` with paths relative to the block and cell, pin and domain references tagged
# (`c:` cell, `s:` the block itself, `p:` pin; an included domain is an `SI` record, not a member).
proc dump_obligations {} {
 global defaults assignments hard_clauses clause_origins registry bobj_info bobj_term bodies_run
 dict for {key value} $defaults {
  if {![dict exists $assignments $key]} { dict set assignments $key [list $value [list {<library-default>} 0] 1] }
 }
 dict for {key record} $assignments {
  lassign $key id property
  lassign [object $id] kind path
  set scoped [info exists bobj_info($id)]
  # A clause that names a set (as its target or among its values) is an `SS` record of the top term.
  set records [list $record]
  # Keep each distinct authored cumulative clause and its source. get_property
  # observes the effective intersection; native validation discharges all clauses.
  if {[dict exists $hard_clauses $key]} { set records [dict get $hard_clauses $key] }
  foreach record $records {
   lassign $record value source is_default
   if {$is_default eq {}} { set is_default 0 }
   set with_set [sets_is $id]
   set type [lindex [dict get $registry $property] 1]
   if {$type in {cells pins pin_pairs}} { foreach member $value { if {[sets_is $member]} { set with_set 1 } } }
   set origins [list $source]
   if {!$is_default && [dict exists $clause_origins [list $key $value]]} { set origins [dict get $clause_origins [list $key $value]] }
   # The terminals of a network domain are plain pins, as the flat evaluation writes them: the
   # members of a set that gave them are listed here, so every reader of the root set sees the domain's
   # terminals (a design that gives a million terminals to a domain writes them in its bodies).
   if {$with_set && $property eq {RT_REACHABILITY_TERMINALS} && ![sets_is $id]} { set value [sets_expand $value]; set with_set 0 }
   set type [lindex [dict get $registry $property] 1]
   set includes {}
   foreach source $origins {
    lassign $source file line
    if {$with_set} {
     set fields [list SS 0 $kind $property $type $file $line $is_default [expr {[sets_is $id] ? $path : "path:$path"}]]
     if {$type in {cells pins pin_pairs}} {
      foreach member $value {
       lassign [object $member] member_kind member_path
       if {[sets_is $member]} { lappend fields $member_path } elseif {$member_kind eq {cell}} { lappend fields c:$member_path } else { lappend fields p:$member_path }
      }
     } elseif {$type in {alternatives elements planes position position_nm orientation placement ratio}} { lappend fields {*}$value } else { lappend fields $value }
     emit $fields
     continue
    }
    if {$scoped} { set fields [list SO $bobj_term($id) $path $kind $property $type $file $line $is_default] } else { set fields [list O $path $kind $property $type $file $line $is_default] }
    if {$type in {cells pins pin_pairs}} {
     foreach member $value {
      lassign [object $member] member_kind member_path
      if {!$scoped} { lappend fields $member_path; continue }
      if {$member_kind eq {domain}} { lappend includes $member_path } elseif {$member_kind eq {cell}} { lappend fields [expr {$member_path eq {} ? {s:} : "c:$member_path"}] } else { lappend fields p:$member_path }
     }
    } elseif {$type in {alternatives elements planes position position_nm orientation placement ratio}} { lappend fields {*}$value } else { lappend fields $value }
    emit $fields
   }
   foreach reference [lsort -unique $includes] { emit [list SI $bobj_term($id) $path $reference] }
  }
 }
 global emit_stats sets_overhead
 global t_boot t_loaded t_script t_paths input_object_count
 if {$emit_stats} {
  emit [list STATS [expr {[interp invokehidden rt info cmdcount] - $sets_overhead}] $bodies_run]
  emit [list TIMES $t_boot $t_loaded $t_script [clock milliseconds]]
  # Absolute stamp (thirteen digits, like TIMES): the output size must not depend on the clock. The count is of the design's input objects.
  emit [list TPATHS $t_paths $input_object_count]
 }
}
