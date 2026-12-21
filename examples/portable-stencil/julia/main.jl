using Distributed
using JSON
include("StencilKernel.jl")

"""Factor a resolved domain count the same way as the Python planner."""
function process_grid(count)
    best = nothing
    for px in 1:count
        count % px == 0 || continue
        rest = count ÷ px
        for py in 1:rest
            rest % py == 0 || continue
            grid = (px, py, rest ÷ py)
            score = (maximum(grid) - minimum(grid), grid)
            if best === nothing || score < best[1]
                best = (score, grid)
            end
        end
    end
    return best[2]
end

function combinations(items, k)
    results = Vector{Vector{eltype(items)}}()
    chosen = eltype(items)[]
    function rec(start)
        if length(chosen) == k
            push!(results, copy(chosen))
            return
        end
        for index in start:length(items)
            push!(chosen, items[index])
            rec(index + 1)
            pop!(chosen)
        end
    end
    k == 0 ? [eltype(items)[]] : (rec(1); results)
end

function socket_assignments(capacities)
    n = sum(capacities)
    results = Vector{Vector{Int}}()
    function walk(socket, used)
        if socket == length(capacities)
            assignment = fill(length(capacities) - 1, n)
            for (index, ranks) in enumerate(used)
                for rank in ranks
                    assignment[rank+1] = index - 1
                end
            end
            push!(results, assignment)
            return
        end
        remaining = [rank for rank in 0:n-1 if all(rank ∉ chosen for chosen in used)]
        for chosen in combinations(remaining, capacities[socket+1])
            walk(socket + 1, [used; [chosen]])
        end
    end
    walk(0, Vector{Int}[])
    return results
end

"""Derive placement directly from portable model facts; no RackTwin SDK."""
function plan_stencil(facts, shape)
    facts["format"] == "computwin-numa-facts-v1" ||
        error("unsupported NUMA facts format: found $(facts["format"]), accepted computwin-numa-facts-v1")
    facts["runtime_observed"] === false || error("Portable configured facts require runtime_observed=false")
    all(>(0), shape) || error("Positive local dimensions required")
    facts["domains"] isa AbstractVector || error("Configured domains must be an array")
    components = Set{String}()
    for domain in facts["domains"]
        for field in ("id", "socket", "owner")
            value = domain[field]
            value isa AbstractString && !isempty(strip(value)) || error("Configured identities must be nonempty strings")
        end
        for field in ("cpus", "memory")
            members = domain[field]
            members isa AbstractVector && !isempty(members) || error("CPU/memory membership requires arrays of component identities")
            for component in members
                component isa AbstractString && !isempty(strip(component)) || error("Component identities must be nonempty strings")
                component in components && error("A component has conflicting or duplicated membership")
                push!(components, component)
            end
        end
    end
    domains = sort(collect(facts["domains"]); by=d -> d["id"])
    isempty(domains) && error("A stencil needs at least one configured domain")
    length(unique(d["owner"] for d in domains)) == 1 || error("Select one topology owner")
    length(unique(d["id"] for d in domains)) == length(domains) || error("Duplicate domain identity")
    sockets = sort(unique(d["socket"] for d in domains))
    baseline = [findfirst(==(d["socket"]), sockets) - 1 for d in domains]
    capacities = [count(==(socket), baseline) for socket in 0:length(sockets)-1]
    grid = process_grid(length(domains))
    n = length(domains)
    traffic = zeros(Int, n, n)
    for sender in 0:n-1, receiver in 0:n-1
        sender == receiver && continue
        a, b = StencilKernel.coordinate(sender, grid), StencilKernel.coordinate(receiver, grid)
        values = 1
        adjacent = true
        for i in 1:3
            delta = abs(a[i] - b[i])
            if delta > 1
                adjacent = false
            elseif delta == 0
                values *= shape[i]
            end
        end
        if adjacent
            traffic[sender+1, receiver+1] = 8 * values
        end
    end
    cost(assignment) = sum(traffic[s, d] for s in 1:n for d in 1:n if assignment[s] != assignment[d]; init=0)
    best, selected, examined = nothing, Int[], 0
    for assignment in socket_assignments(capacities)
        examined += 1
        candidate = cost(assignment)
        if best === nothing || (candidate, assignment) < best
            best = (candidate, copy(assignment))
            selected = assignment
        end
    end
    available = [findall(==(socket), baseline) for socket in 0:length(sockets)-1]
    mapping = [popfirst!(available[socket+1]) for socket in selected]
    return (domains=domains, baseline=baseline, selected=selected, mapping=mapping, grid=grid,
            traffic=traffic, before=cost(baseline), after=best[1], examined=examined)
end

function execute_assignment(plan, shape, mapping, processes)
    grid = plan.grid
    n = length(plan.domains)
    total = n * prod(shape)
    futures = Future[]
    actual_traffic = zeros(Int, n, n)
    gx, gy = grid[1] * shape[1], grid[2] * shape[2]
    for rank in 0:n-1
        needed = StencilKernel.dependencies(rank, shape, grid)
        for index in needed
            x, y, z = index % gx, (index ÷ gx) % gy, index ÷ (gx * gy)
            sender = StencilKernel.rank_of(x, y, z, shape, grid)
            if sender != rank
                actual_traffic[sender+1, rank+1] += 8
            end
        end
        inputs = [Dict(index => StencilKernel.input_value(index, total, case) for index in needed) for case in 0:2]
        # Each local Julia process is assigned one configured domain explicitly.
        push!(futures, remotecall(StencilKernel.compute_partition, processes[mapping[rank+1]], rank, shape, grid, inputs))
    end
    actual_traffic == plan.traffic || error("Executed halo dependencies disagree with planned cost")
    results = [zeros(total) for _ in 1:3]
    for future in futures
        for (case, output) in enumerate(fetch(future)), (index,value) in output
            results[case][index+1] = value
        end
    end
    return results
end

function execute(facts, shape)
    plan = plan_stencil(facts, shape)
    processes = addprocs(length(plan.domains); exeflags=`--startup-file=no --threads=1`)
    try
        kernel = joinpath(@__DIR__, "StencilKernel.jl")
        for pid in processes
            remotecall_wait(Base.include, pid, Main, kernel)
        end
        before = execute_assignment(plan, shape, collect(1:length(plan.domains)), processes)
        after = execute_assignment(plan, shape, plan.mapping, processes)
        summaries = []
        for case in 0:2
            reference = StencilKernel.global_reference(shape, plan.grid, case)
            before[case+1] == after[case+1] == reference || error("Numerical reference mismatch")
            push!(summaries, Dict("case"=>case, "sum_eighths"=>Int(sum(reference)*8),
                 "weighted_sum_eighths"=>sum(i*Int(v*8) for (i,v) in enumerate(reference))))
        end
        return Dict("status"=>"passed", "language"=>"julia", "runtime_version"=>string(VERSION),
            "execution"=>"local_distributed_workers", "local_shape"=>collect(shape),
            "source_uri"=>facts["source_uri"], "baseline_cross_socket_bytes"=>plan.before,
            "optimized_cross_socket_bytes"=>plan.after, "total_halo_bytes"=>sum(plan.traffic),
            "assignments_examined"=>plan.examined, "socket_assignment"=>plan.selected,
            "partition_to_domain"=>[plan.domains[d]["id"] for d in plan.mapping],
            "partition_to_worker"=>processes[plan.mapping], "numerical_cases"=>summaries,
            "all_outputs_equal"=>true, "physical_numa_binding"=>"not_performed",
            "traffic_scope"=>"unique FP64 halo values per recipient; excludes runtime transport framing")
    finally
        rmprocs(processes)
    end
end

function main(args)
    length(args) in (1,4) || error("Usage: main.jl FACTS.json [LOCAL_X LOCAL_Y LOCAL_Z]")
    facts = JSON.parsefile(args[1])
    shape = length(args)==4 ? Tuple(parse.(Int,args[2:4])) : (16,4,4)
    println(JSON.json(execute(facts,shape)))
end

if abspath(PROGRAM_FILE) == @__FILE__
    try
        main(ARGS)
    catch exception
        println(stderr, JSON.json(Dict("status"=>"failed", "error"=>sprint(showerror,exception))))
        exit(1)
    end
end
