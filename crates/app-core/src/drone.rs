//! The drone check of a project (§6.5): `physics::drone` on the bench, fed by the battery part
//! it names.

use crate::project::Project;
use crate::{parts, sim};
use physics::drone::{Battery, Report, check};

/// What the project's drone can do on its battery as charged now.
/// shortcut: the battery's own parameters, not the circuit's solution; use the solved supply
/// once brushless motors are parts of the circuit.
pub fn report(project: &Project) -> Result<Report, String> {
    let mech = project.mech.as_ref().ok_or("the project has no 3D bench")?;
    let drone = mech.drone.as_ref().ok_or("the bench has no drone")?;
    let id = (drone.battery.as_ref()).ok_or("the drone names no battery")?;
    let part = battery(project, id)?;
    let p = |key: &str| project.param(part, key);
    let (chem, capacity) = (p("chem"), p("capacity_mah"));
    check(
        mech,
        &Battery {
            ocv: &|soc| p("v") * sim::ocv_frac(chem, soc),
            r_ohm: p("r_int").max(1e-3),
            soc: p("soc").clamp(0.0, 1.0),
            life_h: &|a| sim::battery_life_h(chem, capacity, 1.0, a * 1e3),
            i_max_a: Some(p("i_max")).filter(|&i| i > 0.0),
        },
    )
}

/// The battery part a drone names.
pub(crate) fn battery<'a>(project: &'a Project, id: &str) -> Result<&'a crate::Part, String> {
    (project.parts.iter())
        .find(|p| p.id == id && parts::model(&p.kind) == "battery")
        .ok_or_else(|| format!("drone: `{id}` is not a battery"))
}
