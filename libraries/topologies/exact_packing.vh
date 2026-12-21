// Include inside a module. Authored physical packing policy: dimensions are
// maxima. Prefer the fewest-row exact rectangle, otherwise a partial final row.
// These constant functions account for explicit populations, not workloads.
function integer rt_exact_row_width;
    input integer population, max_width, max_rows;
    integer rows, found;
    begin
        rt_exact_row_width=0;
        found=0;
        if(population>0 && max_width>0 && max_rows>0 && population<=max_width*max_rows) begin
            rt_exact_row_width=max_width;
            for(rows=(population+max_width-1)/max_width;rows<=max_rows;rows=rows+1)
                if(!found && population%rows==0) begin
                    rt_exact_row_width=population/rows;
                    found=1;
                end
        end
    end
endfunction

// Each physical row owns enough devices to cover its own population. Spare
// capacity in another row cannot replace a required owner in this row.
function integer rt_row_owner_count;
    input integer population, row_width, capacity_per_owner;
    integer remainder;
    begin
        rt_row_owner_count=0;
        if(population>0 && row_width>0 && capacity_per_owner>0) begin
            remainder=population%row_width;
            rt_row_owner_count=(population/row_width)*((row_width+capacity_per_owner-1)/capacity_per_owner)
                +(remainder+capacity_per_owner-1)/capacity_per_owner;
        end
    end
endfunction
