use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use rust_game_engine::GridCoord;

use super::NavError;

/// A one-way exit, entrance, and time spent traveling between maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapConnection {
    /// Map containing the exit.
    pub from_map: String,
    /// Exit tile.
    pub from_tile: GridCoord,
    /// Map containing the entrance.
    pub to_map: String,
    /// Entrance tile.
    pub to_tile: GridCoord,
    /// Time spent in transit; does not include walking to the exit.
    pub duration: Duration,
}

/// Directed connectivity between maps.
#[derive(Debug, Clone, Default)]
pub struct MapGraph {
    connections: Vec<MapConnection>,
}

/// Connections to traverse in order. Local routes between entrances and
/// exits must be calculated separately on each map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapRoute {
    /// Ordered directed connections.
    pub connections: Vec<MapConnection>,
}

impl MapGraph {
    /// Adds a directed connection.
    pub fn add(&mut self, connection: MapConnection) -> Result<(), NavError> {
        if connection.from_map.is_empty()
            || connection.to_map.is_empty()
            || connection.duration.is_zero()
        {
            return Err(NavError::InvalidConnection);
        }
        self.connections.push(connection);
        Ok(())
    }

    /// Finds a route with the fewest map transitions, or `None` if unreachable.
    pub fn route(&self, from: &str, to: &str) -> Option<MapRoute> {
        if from == to {
            return Some(MapRoute {
                connections: Vec::new(),
            });
        }
        let mut queue = VecDeque::from([from.to_owned()]);
        let mut visited = HashSet::from([from.to_owned()]);
        let mut previous: HashMap<String, usize> = HashMap::new();
        while let Some(map) = queue.pop_front() {
            for (index, edge) in self
                .connections
                .iter()
                .enumerate()
                .filter(|(_, edge)| edge.from_map == map)
            {
                if visited.insert(edge.to_map.clone()) {
                    previous.insert(edge.to_map.clone(), index);
                    if edge.to_map == to {
                        let mut cursor = to;
                        let mut route = Vec::new();
                        while cursor != from {
                            let connection = &self.connections[*previous.get(cursor)?];
                            route.push(connection.clone());
                            cursor = &connection.from_map;
                        }
                        route.reverse();
                        return Some(MapRoute { connections: route });
                    }
                    queue.push_back(edge.to_map.clone());
                }
            }
        }
        None
    }
}

/// Where a traveler is, including transit while maps are unloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TravelLocation {
    /// At a tile on a map.
    OnMap { map: String, tile: GridCoord },
    /// Between the two endpoints of a connection.
    InTransit {
        connection: MapConnection,
        remaining: Duration,
    },
}

/// Host-driven travel state; it can advance without either map being loaded.
#[derive(Debug, Clone)]
pub struct MapTravel {
    location: TravelLocation,
}

impl MapTravel {
    /// Starts at a map tile.
    pub fn new(map: impl Into<String>, tile: GridCoord) -> Result<Self, NavError> {
        let map = map.into();
        if map.is_empty() {
            return Err(NavError::InvalidConnection);
        }
        Ok(Self {
            location: TravelLocation::OnMap { map, tile },
        })
    }

    /// Current logical location.
    pub fn location(&self) -> &TravelLocation {
        &self.location
    }

    /// Begin a transition after the host has moved the traveler to its exit.
    pub fn begin(&mut self, connection: &MapConnection) -> Result<(), NavError> {
        if connection.duration.is_zero()
            || connection.from_map.is_empty()
            || connection.to_map.is_empty()
        {
            return Err(NavError::InvalidConnection);
        }
        if !matches!(&self.location, TravelLocation::OnMap { map, tile } if *map == connection.from_map && *tile == connection.from_tile)
        {
            return Err(NavError::InvalidRoute);
        }
        self.location = TravelLocation::InTransit {
            connection: connection.clone(),
            remaining: connection.duration,
        };
        Ok(())
    }

    /// Advances a transition and returns unused time after arrival.
    pub fn advance(&mut self, elapsed: Duration) -> Duration {
        if let TravelLocation::InTransit {
            connection,
            remaining,
        } = &mut self.location
        {
            if elapsed >= *remaining {
                let unused = elapsed - *remaining;
                self.location = TravelLocation::OnMap {
                    map: connection.to_map.clone(),
                    tile: connection.to_tile,
                };
                return unused;
            }
            *remaining -= elapsed;
            Duration::ZERO
        } else {
            elapsed
        }
    }

    /// Updates the logical tile after the host moves within the current map.
    pub fn set_tile(&mut self, tile: GridCoord) -> Result<(), NavError> {
        match &mut self.location {
            TravelLocation::OnMap { tile: current, .. } => {
                *current = tile;
                Ok(())
            }
            TravelLocation::InTransit { .. } => Err(NavError::InvalidRoute),
        }
    }
}
