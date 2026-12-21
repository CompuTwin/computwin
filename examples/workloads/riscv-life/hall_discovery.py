"""Strict hall incidence policy over admitted capture identities."""
from collections import defaultdict


def validate(devices, definitions, relations, endpoint, cuts, require):
    rows=defaultdict(lambda: {'compute':set(),'leaf':set(),'spine':set(),'racks':defaultdict(set)})
    switches=[]; locations={}; halls=set(); datacenters=set()
    for owner,(kind,sid,ancestry) in devices.items():
        bykind={n['kind']:n['path'] for n in ancestry}
        row=bykind['row'];halls.add(bykind['hall']);datacenters.add(bykind['datacenter'])
        tier='compute' if kind=='compute' else definitions[sid]['switch_tier']
        require(tier in ('compute','leaf','spine'),'unsupported hall switch tier')
        rows[row][tier].add(owner);rows[row]['racks'][bykind['rack']].add(tier)
        locations[owner]=(tier,row)
        if kind=='switch':switches.append((owner,tier,row,bykind['hall'],bykind['rack']))
    require(len(halls)==len(datacenters)==1,'hall capture requires exactly one hall and datacenter')
    compute_rows=[r for r,v in rows.items() if v['compute']]
    network_rows=[r for r,v in rows.items() if v['spine']]
    require(len(compute_rows) in (2,3,4) and len(network_rows)==1,'unsupported hall row population')
    spineowners=rows[network_rows[0]]['spine'];leaves=set();boardowners=set()
    leaf_counts=set();board_counts=set();tray_board_factors=set()
    for row,v in rows.items():
        require(all(len(roles)==1 for roles in v['racks'].values()),'mixed hall rack roles')
        if v['compute']:
            require(not v['spine'] and len(v['leaf']) in (1,2,4),'invalid compute row tiers')
            compute_racks={next(n['path'] for n in devices[o][2] if n['kind']=='rack') for o in v['compute']}
            require(len(compute_racks)==8,'compute row requires eight compute racks')
            counts={sum(any(n['path']==rack and n['kind']=='rack' for n in devices[o][2]) for o in v['compute']) for rack in compute_racks}
            require(len(counts)==1 and next(iter(counts)) in (1,2,4),'unsupported compute rack board population')
            tray_boards=defaultdict(int);rack_trays=defaultdict(set)
            for owner in v['compute']:
                ancestry=devices[owner][2];tray=ancestry[1]['path'];rack=ancestry[2]['path']
                tray_boards[tray]+=1;rack_trays[rack].add(tray)
            require(len(set(tray_boards.values()))==1 and set(tray_boards.values())<={1,2} and len({len(t) for t in rack_trays.values()})==1 and all(len(t) in (1,2) for t in rack_trays.values()),'unsupported hall tray population')
            tray_board_factors.add((len(next(iter(rack_trays.values()))),next(iter(tray_boards.values()))))
            board_counts.add(len(v['compute']));leaf_counts.add(len(v['leaf']));leaves.update(v['leaf']);boardowners.update(v['compute'])
        else:require(v['spine'] and not v['leaf'],'invalid network row members')
        switch_racks=[next(n['path'] for n in devices[o][2] if n['kind']=='rack') for o in v['leaf']|v['spine']]
        require(len(switch_racks)==len(set(switch_racks)),'switches share a hall rack')
    require(len(tray_board_factors)==1,'inconsistent hall tray/board factors')
    require(len(spineowners) in (1,2,4) and len(leaf_counts)==len(board_counts)==1,'inconsistent hall population')
    adjacency=defaultdict(set);board_incidence=defaultdict(int);leaf_boards=defaultdict(int);seen_ports=set();pairs=set()
    downports=defaultdict(set);spineports=defaultdict(set);spine_uplinks=defaultdict(set)
    def port_index(p):
        owner=p[1];terminal=p[3]
        prefix=owner+'/'
        if terminal.startswith(prefix):
            terminal=terminal[len(prefix):]
        definition=definitions[devices[owner][1]]
        terminals={t['id']:t for t in definition['terminals']}
        require(terminal in terminals,'unsupported hall switch terminal')
        index=terminals[terminal]['logical_index']
        require(type(index) is int,'missing hall switch terminal logical index')
        return index
    def check_pair(a,b,cut=False):
        require(a[0]==b[0]=='fabric','hall cable requires fabric endpoints')
        require(a not in seen_ports and b not in seen_ports,'hall port has multiple cables')
        seen_ports.update((a,b))
        ta,ra=locations[a[1]];tb,rb=locations[b[1]]
        if ta=='leaf' and tb=='compute':a,b=b,a;ta,tb=tb,ta;ra,rb=rb,ra
        if ta=='compute':
            require(not cut,'board cable cuts are unsupported for executable inventories')
            require(tb=='leaf' and ra==rb and port_index(b)<32,'invalid board-to-leaf attachment')
            board_incidence[a[1]]+=1;leaf_boards[b[1]]+=1;downports[b[1]].add(port_index(b))
        else:
            if ta=='spine':a,b=b,a;ta,tb=tb,ta
            require((ta,tb)==('leaf','spine'),'unsupported hall network bypass')
            require(32<=port_index(a)<36 and 0<=port_index(b)<16,'invalid reserved switch port')
            spineports[b[1]].add(port_index(b));spine_uplinks[b[1]].add(port_index(a))
            pair=(a[1],b[1]);require(pair not in pairs,'duplicate leaf-spine incidence');pairs.add(pair)
            if not cut:adjacency[a[1]].add(b[1])
    for relation in relations.values():
        if relation['kind']=='fabric_link':
            require(('physical_cable','',relation['id']) in relations,'hall fabric link lacks physical cable')
            check_pair(endpoint(relation['from']),endpoint(relation['to']))
    declarations=set()
    for cut in cuts:
        require(isinstance(cut,(tuple,list)) and len(cut)==2,'invalid declared cable cut')
        a,b=map(tuple,cut);key=tuple(sorted((a,b)))
        require(key not in declarations,'duplicate declared cable cut');declarations.add(key)
        require(a[1] in locations and b[1] in locations,'foreign declared cable cut')
        check_pair(a,b,True)
    require(set(board_incidence)==boardowners and all(n==1 for n in board_incidence.values()),'incomplete board-leaf incidence')
    require(pairs=={(l,s) for l in leaves for s in spineowners},'incomplete leaf-spine incidence')
    require(all(ports==set(range(len(leaves))) for ports in spineports.values()),'incomplete reserved spine ports')
    require(all(len(ports)==1 for ports in spine_uplinks.values()) and {next(iter(p)) for p in spine_uplinks.values()}==set(range(32,32+len(spineowners))),'inconsistent reserved leaf uplinks')
    for row in compute_rows:
        v=rows[row];expected=len(v['compute'])//len(v['leaf'])
        require(all(leaf_boards[l]==expected and downports[l]==set(range(expected)) for l in v['leaf']),'unbalanced or incomplete row leaf attachment')
    require(all(adjacency[a]&adjacency[b] for a in leaves for b in leaves if a!=b),'disconnected hall spine transport')
    return tuple(sorted(switches))
