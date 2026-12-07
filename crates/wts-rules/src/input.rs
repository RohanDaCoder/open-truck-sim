//! What the simulation tells the rules each frame. Plain numbers: no engine types, so the rules
//! test without a truck.

/// One frame of truck state. Metres, seconds, kg, m/s unless a name says otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RulesInput {
    /// Frame time, seconds of real time.
    pub dt: f32,
    /// Game seconds per real second (`fuel::time_scale`): fuel and fatigue run on game time.
    pub time_scale: f32,
    pub speed_mps: f32,
    /// The posted limit where the truck is, m/s; 0 when unknown.
    pub speed_limit_mps: f32,
    pub rpm: f32,
    /// Torque the cylinders make before friction, N m (spec `rules.md` 1.2).
    pub gross_torque_nm: f32,
    pub throttle: f32,
    pub engine_running: bool,
    pub parking_brake: bool,
    pub lights_on: bool,
    pub night: bool,
    /// Position, metres in the world frame.
    pub position: [f64; 3],
    /// Impact this frame: relative speed along the contact normal, m/s (0 = no contact), and the
    /// part of the truck hit.
    pub impact_speed_mps: f32,
    pub impact_zone: ImpactZone,
    /// Masses for the impact: truck, trailer (0 if none), cargo, kg.
    pub truck_mass_kg: f32,
    pub trailer_mass_kg: f32,
    pub cargo_mass_kg: f32,
    pub trailer_attached: bool,
    /// Trailer dragged while not properly coupled.
    pub trailer_dragged: bool,
    /// A traffic light the truck crossed on red this frame, or wrong-way driving, as detected by the sim.
    pub crossed_red: bool,
    pub wrong_way: bool,
    /// Speed camera passed this frame.
    pub camera_passed: bool,
    /// A police car is watching (changes the check delay and probability row).
    pub police_near: bool,
    /// Player level (the economy lane's), for the fine factor.
    pub player_level: u32,
    /// At a rest area and stopped, so sleep may begin.
    pub at_rest_area: bool,
    /// Standing in a gas station refuel zone.
    pub at_gas_station: bool,
}

/// Where a hit landed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImpactZone {
    #[default]
    Front,
    Side,
    Rear,
    Roof,
}
