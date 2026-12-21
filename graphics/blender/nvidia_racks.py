"""Original simplified meshes traced from the cited public hardware diagrams.

Mechanical details without published measurements are visual approximations.
Reference equipment is a separate semantic group, never live fabric inventory.
"""

U = 0.04445
RACK_SIZE = (0.6, 2.236, 1.2)
TRAY_SIZE = (0.4826, U, 0.83)
FIRST_U = 0.065
GB_GUIDE = "https://docs.nvidia.com/dgx/dgxgb200-user-guide/hardware.html"
GB_ELEVATION = "https://docs.nvidia.com/mission-control/docs/rack-bring-up-install/2.0.0/config-for-provisioning/manual-addition-gb200-rack-entries.html"
MGX_SIZE = "https://www.opencompute.org/products/525/cheval-group-open-rack-v3-nvidia-mgx-rack-for-gb200-nvl72"
VR_GUIDE = "https://developer.nvidia.com/blog/?p=113993"
PROFILES = {
    "gb200": {"label": "GB200 NVL72", "reference_url": GB_GUIDE, "elevation_url": GB_ELEVATION,
              "dimension_url": MGX_SIZE, "elevation_basis": "published_48u_positions", "nvlink_generation": 5},
    "gb300": {"label": "GB300 NVL72", "reference_url": GB_GUIDE, "elevation_url": GB_ELEVATION,
              "dimension_url": MGX_SIZE, "elevation_basis": "published_48u_positions", "nvlink_generation": 5},
    "vera_rubin": {"label": "Vera Rubin NVL72", "reference_url": VR_GUIDE, "elevation_url": VR_GUIDE,
                   "dimension_url": MGX_SIZE, "elevation_basis": "diagram_proportions_not_verified_ru_positions", "nvlink_generation": 6},
}
COMPUTE_UNITS = list(range(11, 19)) + list(range(28, 38))
NVLINK_UNITS = list(range(19, 28))
POWER_UNITS = list(range(6, 10)) + list(range(39, 43))
MANAGEMENT_UNITS = [44, 45]


class Placed:
    def __init__(self, geo, prefix, offset):
        self.geo, self.offset = geo, offset
        fields = prefix.split(".")
        self.prefix = ".".join([fields[0], fields[1], ""]) if fields[0] == "Reference" else prefix
        if fields[0] == "Reference":
            if not hasattr(geo, "reference_slots"): geo.reference_slots = []
            geo.reference_slots.append((prefix.rstrip("."), offset))

    def _center(self, center):
        return tuple(a + b for a, b in zip(center, self.offset))

    def box(self, group, mat, center, size, bevel=0):
        self.geo.box(self.prefix + group, mat, self._center(center), size, bevel)

    def cylinder(self, group, mat, center, radius, depth, axis="Y", segments=12):
        self.geo.cylinder(self.prefix + group, mat, self._center(center), radius, depth, axis, segments)


def slot(geo, group, x, y, z, width, height):
    geo.box(group + ".Socket", "socket", (x, y, z), (width, 0.004, height))
    geo.box(group + ".Lip", "edge", (x, y - 0.0022, z - height / 2), (width, 0.001, 0.001))


def compute_tray(geo, family):
    w, h, d = TRAY_SIZE
    geo.box("Chassis.Shell", "case", (0, 0.013, h / 2), (0.445, d - 0.026, h), 0.0007)
    front = -d / 2 + 0.012
    geo.box("Front.Faceplate", "champagne", (0, front, h / 2), (w, 0.01, h - 0.002), 0.0005)
    for x in [-0.225, 0.225]:
        geo.box("Handles.Latches", "champagne", (x, -d / 2 + 0.003, h / 2), (0.021, 0.006, h - 0.004), 0.0007)
        geo.box("Handles.Recess", "socket", (x, -d / 2 - 0.00001, h / 2), (0.010, 0.00002, h - 0.017))
    y = front - 0.006
    if family == "vera_rubin":
        # Fanless modular front bays: two SuperNIC banks around a central DPU.
        for bank in [-1, 1]:
            for index in range(4):
                x = bank * (0.068 + index * 0.037)
                geo.box("Front.ModularBays", "face", (x, y, h / 2), (0.033, 0.002, h - 0.006))
                slot(geo, "Ports.SuperNIC", x, y - 0.001, 0.017, 0.021, 0.008)
                geo.box("Front.ReleaseTabs", "champagne", (x, y - 0.003, 0.032), (0.020, 0.002, 0.003))
        geo.box("Front.DPUBay", "champagne", (0, y, h / 2), (0.078, 0.003, h - 0.007))
        for x in [-0.019, 0.019]:
            slot(geo, "Ports.DPU", x, y - 0.003, 0.017, 0.018, 0.008)
    else:
        # Two cluster-network banks, central vertical E1.S caddies, management.
        for x in [-0.18, -0.138, 0.133, 0.176]:
            slot(geo, "Ports.Cluster", x, y, 0.011, 0.022, 0.008)
        for x in [-0.063, -0.038, -0.013, 0.012]:
            geo.box("Drives.E1S", "face", (x, y, h / 2), (0.021, 0.003, 0.035))
            geo.box("Drives.Latches", "champagne", (x, y - 0.002, h / 2), (0.013, 0.001, 0.030))
        for side in [-1, 1]:
            for index in range(14):
                x = side * (0.10 + index * 0.0077)
                geo.box("Front.VentGrille", "socket", (x, y, 0.032), (0.0023, 0.002, 0.010))
        slot(geo, "Ports.Management", 0.060, y, 0.024, 0.014, 0.012)
        for x in ([0.10, 0.132, 0.168] if family == "gb200" else [0.147, 0.179]):
            slot(geo, "Ports.Storage", x, y - 0.002, 0.032, 0.022, 0.007)
    geo.box("Front.Status", "led", (0.086, y, 0.015), (0.002, 0.003, 0.003))
    for x in [-0.18, 0.18]:
        geo.box("Rear.BlindMateHousings", "socket", (x, d / 2 - 0.008, h / 2), (0.060, 0.016, 0.028))
        geo.box("Rear.BlindMateContacts", "contact", (x, d / 2 - 0.0005, h / 2), (0.046, 0.001, 0.017))


def nvlink_tray(geo, family):
    h = U
    geo.box("NVLink.Chassis", "case", (0, 0, h / 2), (0.445, 0.81, h))
    geo.box("NVLink.Face", "champagne", (0, -0.41, h / 2), (0.4826, 0.01, h - 0.003))
    for x in [-0.22, 0.22]:
        geo.box("NVLink.Handles", "champagne", (x, -0.423, h / 2), (0.014, 0.02, 0.032))
    for x in [-0.17, -0.144, -0.118]:
        slot(geo, "NVLink.ServicePorts", x, -0.416, h / 2, 0.015, 0.008)
    if family == "gb200":
        for i in range(21):
            geo.box("NVLink.Grille", "socket", (-0.07 + i * 0.012, -0.416, h / 2), (0.005, 0.001, 0.023))
    elif family == "vera_rubin":
        for x in [-0.05, 0.045, 0.14]:
            geo.box("NVLink.ModularSeams", "face", (x, -0.416, h / 2), (0.001, 0.001, 0.033))
    geo.box("NVLink.Status", "led", (-0.09, -0.416, h / 2), (0.002, 0.001, 0.003))


def power_shelf(geo, family):
    geo.box("PowerShelf.Chassis", "frame", (0, 0, U / 2), (0.48, 0.8, U - 0.002))
    for index in range(6):
        x = -0.195 + index * 0.078
        geo.box("PowerShelf.Module", "face", (x, -0.41, U / 2), (0.073, 0.025, U - 0.005))
        if family == "vera_rubin":
            # Liquid-cooled power system, no invented fan grille on the front.
            geo.box("PowerShelf.ServiceRecess", "socket", (x, -0.423, U / 2), (0.055, 0.001, 0.018))
        else:
            geo.cylinder("PowerShelf.FanRim", "edge", (x, -0.423, U / 2), 0.017, 0.001, segments=12)
            geo.cylinder("PowerShelf.FanRecess", "socket", (x, -0.424, U / 2), 0.013, 0.001, segments=12)
        geo.box("PowerShelf.Release", "edge", (x + 0.030, -0.424, U / 2), (0.004, 0.002, 0.025))


def management_tray(geo):
    geo.box("Management.Chassis", "case", (0, 0, U / 2), (0.48, 0.5, U - 0.002))
    geo.box("Management.Face", "champagne", (0, -0.414, U / 2), (0.48, 0.014, U - 0.002))
    for row in range(2):
        for column in range(24):
            geo.box("Management.Ports", "socket", (-0.20 + column * 0.017, -0.422, 0.012 + row * 0.018), (0.012, 0.001, 0.010))


def rack(geo, family):
    h = RACK_SIZE[1]
    geo.box("Frame.Base", "frame", (0, 0, 0.03), (0.6, 1.2, 0.06), 0.003)
    geo.box("Frame.Top", "frame", (0, 0, h - 0.022), (0.6, 1.2, 0.044), 0.003)
    for x in [-0.28, 0.28]:
        for y in [-0.57, 0.57]:
            geo.box("Frame.Uprights", "frame", (x, y, h / 2), (0.04, 0.06, h - 0.06), 0.002)
        for z in [0.1, 0.50, 1.70, h - 0.08]:
            geo.box("Frame.Reinforcements", "frame", (x, 0, z), (0.033, 1.08, 0.033))
        # Open sides expose the authored devices and rear services.
        geo.box("Frame.RearExtension", "face", (x, 0.514, h / 2), (0.025, 0.132, h - 0.09))
    for x in [-0.246, 0.246]:
        geo.box("Rails.BlindMate", "edge", (x, -0.49, 1.12), (0.013, 0.02, 2.12))
        for unit in range(48):
            geo.box("Rails.Slots", "socket", (x, -0.501, FIRST_U + unit * U + U / 2), (0.007, 0.001, 0.016))
    for low, high in [(FIRST_U + 10 * U - 0.012, FIRST_U + 37 * U + 0.01),
                      (FIRST_U + 43 * U - 0.008, FIRST_U + 45 * U + 0.012)]:
        for x in [-0.259, 0.259]:
            geo.box("Bezel.Vertical", "champagne", (x, -0.522, (low + high) / 2), (0.021, 0.036, high - low), 0.004)
        for z in [low, high]:
            geo.box("Bezel.Crossbar", "champagne", (0, -0.522, z), (0.536, 0.036, 0.018), 0.004)
    for unit in [1, 2, 3, 4, 5, 10, 38, 43, 46, 47, 48]:
        geo.box("Reference.Blanking", "frame", (0, -0.47, FIRST_U + (unit - 0.5) * U), (0.48, 0.02, U - 0.002))
    # Four rear NVLink cartridge columns behind the central compute/switch bank.
    for x in [-0.168, -0.056, 0.056, 0.168]:
        geo.box("NVLinkSpine.Cartridges", "socket", (x, 0.35, 1.12), (0.100, 0.16, 1.28), 0.001)
        geo.box("NVLinkSpine.Braces", "frame", (x, 0.438, 1.12), (0.089, 0.016, 1.30))
        for i in range(27):
            z = FIRST_U + (10 + i + 0.5) * U
            geo.box("NVLinkSpine.BlindMate", "edge", (x, 0.259, z), (0.074, 0.015, 0.012))
    # Cooling and power remain separate recognizable services at the rear.
    for side in [-1, 1]:
        x = side * 0.243
        geo.cylinder("Cooling.Manifolds", "edge", (x, 0.47, 1.13), 0.018, 1.95, axis="Z", segments=12)
        for unit in COMPUTE_UNITS + NVLINK_UNITS:
            z = FIRST_U + (unit - 0.5) * U
            geo.cylinder("Cooling.BlindMateCouplers", "cool" if side < 0 else "warm", (x, 0.448, z), 0.006, 0.030, segments=8)
        geo.cylinder("Cooling.FacilityCouplings", "edge", (x, 0.48, 2.115), 0.027, 0.09, axis="Z", segments=12)
    for x in [-0.215, 0.215]:
        geo.box("Power.Busbars", "contact", (x, 0.547, 1.12), (0.017, 0.018, 2.04))
    if family == "vera_rubin":
        for x in [-0.215, 0.215]:
            geo.box("Cooling.LiquidCooledBusbar", "edge", (x, 0.557, 1.12), (0.027, 0.009, 2.04))
        for x in [-0.10, 0.10]:
            geo.box("Power.EnergyStorage", "socket", (x, 0.48, 0.19), (0.17, 0.12, 0.18))
    else:
        for z in [0.35, 0.70, 1.05, 1.40, 1.75]:
            geo.box("CableManagement.Retainers", "frame", (0, 0.574, z), (0.38, 0.032, 0.025))
    # Full population is exported for Blender review but hidden by the runtime.
    for index, unit in enumerate(COMPUTE_UNITS):
        compute_tray(Placed(geo, "Reference.Compute.%02d." % (index + 1), (0, -0.08, FIRST_U + (unit - 1) * U)), family)
    for index, unit in enumerate(NVLINK_UNITS):
        nvlink_tray(Placed(geo, "Reference.NVLink.%02d." % (index + 1), (0, -0.08, FIRST_U + (unit - 1) * U)), family)
    for index, unit in enumerate(POWER_UNITS):
        power_shelf(Placed(geo, "Reference.Power.%02d." % (index + 1), (0, -0.08, FIRST_U + (unit - 1) * U)), family)
    for index, unit in enumerate(MANAGEMENT_UNITS):
        management_tray(Placed(geo, "Reference.Management.%02d." % (index + 1), (0, -0.08, FIRST_U + (unit - 1) * U)))


def asset_specs():
    specs = {}
    for family, profile in PROFILES.items():
        common = {"illustrative_hardware": True, "hardware_family": family, **profile}
        specs["rack_" + family + "_nvl72"] = {
            "dimensions": RACK_SIZE, "build": lambda geo, f=family: rack(geo, f),
            "extra": {**common, "rack_units": 48, "reference_compute_trays": 18, "reference_nvlink_trays": 9,
                      "reference_power_shelves": 8, "reference_management_switches": 2,
                      "reference_population_only": True, "open_front": True,
                      "support_population_verified": family != "vera_rubin",
                      "dimension_basis": "MGX review envelope; verify the installed OEM enclosure"}}
        specs[family + "_compute_tray"] = {
            "dimensions": TRAY_SIZE, "build": lambda geo, f=family: compute_tray(geo, f),
            "extra": {**common, "rack_units": 1, "dimension_basis": "19-inch 1RU; depth and small details illustrative",
                      "modeled_port_count": 10 if family == "vera_rubin" else (8 if family == "gb200" else 7)}}
        specs[family + "_nvlink_tray"] = {
            "dimensions": (0.4826, U, 0.838),
            "build": lambda geo, f=family: nvlink_tray(Placed(geo, "", (0, 0.014, 0)), f),
            "extra": {**common, "rack_units": 1,
                      "dimension_basis": "19-inch 1RU; depth and service details illustrative"}}
    return specs
