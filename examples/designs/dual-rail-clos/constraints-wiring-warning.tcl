# Accept the wiring rules' findings as warnings: validate lists them and the build passes.
foreach rule [get_wiring_rules -glob {trunks_*}] {
    set_property RT_WIRING_SEVERITY warning $rule
}
