//! Repeatable headless workloads for comparing CPU time and allocation traffic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use gameplay::{NavAlgorithm, NavGrid};
use rust_game_engine::{Aabb, Component, Grid, GridCoord, SpatialHash, Vec2, World};

struct CountingAllocator;
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);

// This only measures allocation traffic, not the amount of live memory.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        ALLOCATED_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        // The system allocator has the same contract as this wrapper.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        ALLOCATED_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        ALLOCATED_BYTES.fetch_add(size as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[derive(Clone, Copy)]
struct Position(f32);
#[derive(Clone, Copy)]
struct Velocity(f32);
impl Component for Position {}
impl Component for Velocity {}

fn measure(name: &str, iterations: u32, mut workload: impl FnMut() -> u64) {
    // Warm up caches and verify that the workload executes before measuring.
    black_box(workload());
    let before_count = ALLOCATIONS.load(Ordering::Relaxed);
    let before_bytes = ALLOCATED_BYTES.load(Ordering::Relaxed);
    let start = Instant::now();
    let mut checksum = 0_u64;
    for _ in 0..iterations {
        checksum = checksum.wrapping_add(black_box(workload()));
    }
    let elapsed = start.elapsed();
    let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before_count;
    let bytes = ALLOCATED_BYTES.load(Ordering::Relaxed) - before_bytes;
    println!(
        "{name}: {iterations} iterations, {:.3} ms/iteration, {allocations} allocations, {bytes} requested bytes, checksum {checksum}",
        elapsed.as_secs_f64() * 1000.0 / f64::from(iterations)
    );
}

fn main() {
    let mut world = World::new();
    let mut spatial = SpatialHash::new(4.0).unwrap();
    for index in 0..10_000 {
        let entity = world.spawn().unwrap();
        world.insert(entity, Position(index as f32)).unwrap();
        world.insert(entity, Velocity(0.25)).unwrap();
        let origin = Vec2::new((index % 100) as f32, (index / 100) as f32);
        spatial
            .insert(entity, &Aabb::new(origin, origin + Vec2::ONE).unwrap())
            .unwrap();
    }
    measure("ecs: 10,000 moving entities", 100, || {
        let mut count = 0;
        world
            .query_mut::<(&mut Position, &Velocity)>(|_, (position, velocity)| {
                position.0 += velocity.0;
                count += 1;
            })
            .unwrap();
        assert_eq!(count, 10_000);
        count
    });

    let query_box = Aabb::new(Vec2::new(35.0, 35.0), Vec2::new(45.0, 45.0)).unwrap();
    measure("spatial: 10,000 objects", 1000, || {
        let found = spatial.query(black_box(&query_box)).unwrap();
        assert!(!found.is_empty());
        found.len() as u64
    });

    let grid = Grid::new(GridCoord::new(0, 0), 80, 80, Vec2::ONE).unwrap();
    let mut nav = NavGrid::new(grid);
    for x in (8..80).step_by(8) {
        for y in 0..80 {
            if y % 16 != 7 {
                nav.set_walkable(GridCoord::new(x, y), false).unwrap();
            }
        }
    }
    for algorithm in [NavAlgorithm::AStar, NavAlgorithm::Dijkstra] {
        measure(
            &format!("navigation: 80x80 walls, {algorithm:?}"),
            40,
            || {
                let path = nav
                    .find_path(
                        black_box(GridCoord::new(0, 0)),
                        black_box(GridCoord::new(79, 79)),
                        algorithm,
                        true,
                    )
                    .unwrap()
                    .expect("benchmark route must be reachable");
                black_box(path.cost)
            },
        );
    }
}
