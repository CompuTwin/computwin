module StencilKernel

# Domain operations only. Grid and shape come from the caller, which read them from the machine.
coordinate(rank, grid) = (rank % grid[1], (rank ÷ grid[1]) % grid[2], rank ÷ (grid[1] * grid[2]))

function input_value(index, total, case)
    case == 0 && return 1.0
    case == 1 && return ((index * 17 + 3) % 251 - 125) / 8.0
    return index == total ÷ 2 ? 1.0 : 0.0
end

function points(rank, shape, grid)
    offset = coordinate(rank, grid) .* shape
    return ((x, y, z) for z in offset[3]:offset[3]+shape[3]-1,
                           y in offset[2]:offset[2]+shape[2]-1,
                           x in offset[1]:offset[1]+shape[1]-1)
end

function dependencies(rank, shape, grid)
    gx, gy, gz = grid .* shape
    needed = Set{Int}()
    for (x, y, z) in points(rank, shape, grid), dz in -1:1, dy in -1:1, dx in -1:1
        xx, yy, zz = x + dx, y + dy, z + dz
        if 0 <= xx < gx && 0 <= yy < gy && 0 <= zz < gz
            push!(needed, xx + gx * (yy + gy * zz))
        end
    end
    return needed
end

function compute_partition(rank, shape, grid, inputs)
    gx, gy, gz = grid .* shape
    outputs = Vector{Vector{Tuple{Int,Float64}}}()
    for values in inputs
        output = Tuple{Int,Float64}[]
        for (x, y, z) in points(rank, shape, grid)
            index = x + gx * (y + gy * z)
            value = 0.0
            for dz in -1:1, dy in -1:1, dx in -1:1
                xx, yy, zz = x + dx, y + dy, z + dz
                if 0 <= xx < gx && 0 <= yy < gy && 0 <= zz < gz
                    col = xx + gx * (yy + gy * zz)
                    value += (col == index ? 26.0 : -1.0) * values[col]
                end
            end
            push!(output, (index, value))
        end
        push!(outputs, output)
    end
    return outputs
end

function global_reference(shape, grid, case)
    gx, gy, gz = grid .* shape
    total = gx * gy * gz
    result = zeros(total)
    for z in 0:gz-1, y in 0:gy-1, x in 0:gx-1
        index = x + gx * (y + gy * z)
        value = 0.0
        for zz in max(0,z-1):min(gz-1,z+1), yy in max(0,y-1):min(gy-1,y+1), xx in max(0,x-1):min(gx-1,x+1)
            col = xx + gx * (yy + gy * zz)
            value += (col == index ? 26.0 : -1.0) * input_value(col, total, case)
        end
        result[index+1] = value
    end
    return result
end

function rank_of(x, y, z, shape, grid)
    return x ÷ shape[1] + grid[1] * (y ÷ shape[2]) + grid[1] * grid[2] * (z ÷ shape[3])
end
end
