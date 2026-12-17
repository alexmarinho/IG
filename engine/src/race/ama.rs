//! The memetic racer: a small population, tournament selection, one-point
//! order crossover, and the shared greedy construction as the local search on
//! every child.
//!
//! * The population is [`POP`] solutions, each a shuffled greedy construction.
//! * One generation makes one child. Two parents are picked by tournament:
//!   [`TOURNAMENT`] draws with replacement, the cheapest wins, a tie keeps the
//!   earlier draw. The second parent is drawn again once if it is the first.
//! * The child is a prefix of the first parent followed by every other job of
//!   the second parent, in the second parent's order. Jobs in neither are
//!   rejected.
//! * The local search is `ops::greedy_pass` on the child, which reinserts
//!   whatever the crossover left rejected. With probability 0.35 the child is
//!   then mutated ([`MUTATE_DESTROY`] random jobs removed) and repaired by a
//!   second pass.
//! * The child replaces the most expensive member if it is strictly cheaper.
//!
//! A generation costs one evaluation for the child (produced whole, never
//! priced), the repair passes, and one evaluation to score the result. A
//! population member costs its construction plus one. The method never prices
//! a single move.
//!
//! Credit is checked before each generation and before each population
//! member, so an overshoot is at most one generation or one construction.

use super::{status, Common, Ctx};
use crate::eval::State;
use crate::instance::Instance;

/// Population size. Also what the page shows as this method's parameter.
const POP: usize = 6;
/// Draws per tournament.
const TOURNAMENT: usize = 3;
/// Mutation probability 0.35 as a threshold on a 64-bit draw,
/// `floor(35 * 2^64 / 100)`: an integer comparison, so the decision is the
/// same on every machine.
const MUTATE_THRESHOLD: u64 = 6_456_360_425_798_343_065;
/// Jobs a mutation removes. A child this short or shorter is not mutated.
const MUTATE_DESTROY: usize = 2;

pub struct AmaState {
    population: Vec<State>,
    /// index of the cheapest member
    cheapest: usize,
    generation: u32,
    /// the child being built, reused so that a generation does not allocate
    child: State,
    /// scratch for the crossover: the child's sequence, and which jobs the
    /// first parent's prefix already placed
    child_order: Vec<u32>,
    in_prefix: Vec<bool>,
}

impl AmaState {
    pub fn new(inst: &Instance, common: &mut Common) -> AmaState {
        common.status_key = status::BREEDING;
        common.phase_arg = POP as u32;
        AmaState {
            population: Vec::with_capacity(POP),
            cheapest: 0,
            generation: 0,
            child: State::all_rejected(inst),
            child_order: Vec::with_capacity(inst.n()),
            in_prefix: vec![false; inst.n()],
        }
    }

    /// The cheapest member of the population, or the empty schedule while the
    /// first member is still being built.
    pub fn incumbent<'s>(&'s self, common: &'s Common) -> &'s State {
        self.population.get(self.cheapest).unwrap_or(&common.best)
    }

    pub fn advance(&mut self, ctx: &mut Ctx) {
        if self.population.len() < POP {
            self.breed(ctx);
            if self.population.len() < POP {
                return; // out of credit before the population was complete
            }
        }
        self.evolve(ctx);
    }

    /// Fill the population with independent shuffled greedy constructions.
    fn breed(&mut self, ctx: &mut Ctx) {
        while self.population.len() < POP && ctx.has_credit() {
            let mut member = State::all_rejected(ctx.inst());
            ctx.greedy_pass(&mut member, false);
            ctx.charge_unpriced(); // scoring the member
            ctx.note(member.total(), &member);
            self.population.push(member);
            self.refresh_cheapest(ctx);
        }
        if self.population.len() == POP {
            ctx.status(status::GENERATION, 0);
        }
    }

    fn evolve(&mut self, ctx: &mut Ctx) {
        let inst = ctx.inst();
        while ctx.has_credit() {
            self.generation += 1;

            let first = self.tournament(ctx);
            let mut second = self.tournament(ctx);
            if second == first {
                second = self.tournament(ctx); // one more try; it may still be the same
            }

            self.crossover(ctx, first, second);
            ctx.charge_unpriced(); // the child
            ctx.greedy_pass(&mut self.child, false);

            // The draw is taken on every generation, whatever the child's
            // length, so that the stream does not depend on it.
            let roll = ctx.rng().next_u64();
            if roll < MUTATE_THRESHOLD && self.child.order.len() > MUTATE_DESTROY {
                self.child.remove_random(inst, MUTATE_DESTROY, ctx.rng());
                ctx.greedy_pass(&mut self.child, false);
            }

            ctx.charge_unpriced(); // scoring the finished child
            let cost = self.child.total();

            // The most expensive member, the first of them on a tie.
            let mut worst = 0;
            for k in 1..POP {
                if self.population[k].total() > self.population[worst].total() {
                    worst = k;
                }
            }
            if cost < self.population[worst].total() {
                self.population[worst].clone_from(&self.child);
            }

            ctx.note(cost, &self.child);
            self.refresh_cheapest(ctx);
            ctx.status(status::GENERATION, self.generation);
        }
    }

    /// Pick a parent. Costs no budget: every member's cost is known.
    fn tournament(&self, ctx: &mut Ctx) -> usize {
        let mut winner = ctx.rng().below(POP);
        for _ in 1..TOURNAMENT {
            let k = ctx.rng().below(POP);
            if self.population[k].total() < self.population[winner].total() {
                winner = k;
            }
        }
        winner
    }

    /// Set `self.child` to a prefix of parent `first` followed by the other
    /// jobs of parent `second`, in `second`'s order.
    fn crossover(&mut self, ctx: &mut Ctx, first: usize, second: usize) {
        let prefix_from = &self.population[first].order;
        // The cut is uniform in `1..=len-1`, so that both parents contribute;
        // a parent of one job or none is taken whole. The draw is taken even
        // then, so that the stream does not depend on the parent's length.
        let span = prefix_from.len().saturating_sub(1).max(1);
        let cut = (1 + ctx.rng().below(span)).min(prefix_from.len());

        self.in_prefix.fill(false);
        self.child_order.clear();
        for &job in &prefix_from[..cut] {
            self.in_prefix[job as usize] = true;
            self.child_order.push(job);
        }
        for &job in &self.population[second].order {
            if !self.in_prefix[job as usize] {
                self.child_order.push(job);
            }
        }
        self.child.set_order(ctx.inst(), &self.child_order);
    }

    /// Find the cheapest member (the first of them on a tie) and report its
    /// cost as the racer's current cost.
    fn refresh_cheapest(&mut self, ctx: &mut Ctx) {
        let mut cheapest = 0;
        for k in 1..self.population.len() {
            if self.population[k].total() < self.population[cheapest].total() {
                cheapest = k;
            }
        }
        self.cheapest = cheapest;
        ctx.set_cur_cost(self.population[cheapest].total());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{Body, IgConfig, Method, Racer};
    use crate::rng::{method_seed, Rng};
    use crate::solver::Accept;
    use crate::testing::instance;

    /// The racer constructor takes it for every method; only IG reads it.
    const IG: IgConfig = IgConfig { d: 4, accept: Accept::Current, permute: true };

    /// Nine jobs over three families with asymmetric setups, and rejection
    /// costs such that scheduling wins for some jobs and rejecting for others,
    /// so the population is not six copies of one solution.
    fn fixture() -> Instance {
        instance(
            "ama-fixture",
            3,
            2,
            &[(0, 1, 5, 7), (0, 2, 3, 4), (1, 0, 4, 6), (1, 2, 6, 9), (2, 0, 2, 3), (2, 1, 3, 4)],
            10,
            &[
                (0, 10, 0, 15, 2, 50, 400),
                (1, 8, 5, 30, 3, 60, 400),
                (0, 6, 0, 12, 1, 40, 400),
                (2, 12, 3, 40, 2, 90, 400),
                (1, 7, 10, 25, 5, 30, 400),
                (2, 9, 0, 55, 1, 70, 400),
                (0, 4, 20, 35, 4, 25, 400),
                (1, 11, 2, 60, 2, 85, 400),
                (2, 5, 15, 45, 3, 45, 400),
            ],
        )
    }

    fn run(inst: &Instance, seed: u32, budget: u64, slice: i64) -> Racer {
        let mut r = Racer::new(inst, Method::Ama, seed, budget, IG);
        while r.common.evals < budget {
            let spent = r.advance(inst, slice);
            assert!(spent > 0, "a slice must make progress");
        }
        r
    }

    /// A pinned run: the same seed, budget and instance must give the same
    /// improvement history on every machine, not just the same final cost.
    #[test]
    fn a_fixed_seed_replays_exactly() {
        let inst = fixture();
        let r = run(&inst, 2026, 20_000, 4_096);
        assert_eq!(r.common.trace, vec![(43, 218), (217, 215), (258, 204), (2_873, 202), (3_554, 191)]);
        assert_eq!(r.common.best_cost, 191);
        assert_eq!(r.common.best.order, vec![0, 2, 6, 3, 8, 5, 7]);
        // The last generation is not cut short, so the count passes the budget.
        assert_eq!(r.common.evals, 20_040);
        assert_eq!(r.common.status_arg, 694, "generations run");
    }

    /// One huge slice and many tiny ones are the same run.
    #[test]
    fn slice_size_is_invariant() {
        let inst = fixture();
        let huge = run(&inst, 7, 30_000, 1_000_000_000);
        let tiny = run(&inst, 7, 30_000, 137);
        assert_eq!(huge.common.evals, tiny.common.evals);
        assert_eq!(huge.common.best_cost, tiny.common.best_cost);
        assert_eq!(huge.common.trace, tiny.common.trace);
        assert_eq!(huge.common.best.order, tiny.common.best.order);
        assert_eq!(huge.incumbent().order, tiny.incumbent().order);
        assert_eq!(huge.common.status_arg, tiny.common.status_arg);
    }

    #[test]
    fn pruning_changes_only_wall_clock() {
        let inst = fixture();
        let pruned = run(&inst, 99, 25_000, 512);

        let mut plain = Racer::new(&inst, Method::Ama, 99, 25_000, IG);
        plain.common.prune = false;
        while plain.common.evals < 25_000 {
            plain.advance(&inst, 512);
        }

        assert_eq!(pruned.common.evals, plain.common.evals);
        assert_eq!(pruned.common.trace, plain.common.trace);
        assert_eq!(pruned.common.best_cost, plain.common.best_cost);
        assert_eq!(pruned.common.best.order, plain.common.best.order);
    }

    /// Building the population costs exactly six of the constructions every
    /// other method uses, plus one evaluation each for scoring: replaying
    /// `ops::greedy_pass` on a copy of the racer's stream gives the same total.
    #[test]
    fn the_population_costs_six_shared_constructions_plus_one_each() {
        let inst = fixture();
        const SEED: u32 = 3;

        let mut rng = Rng::new(method_seed(SEED, Method::Ama));
        let mut constructions: u64 = 0;
        for _ in 0..POP {
            let mut s = State::all_rejected(&inst);
            crate::ops::greedy_pass(&inst, &mut s, &mut rng, &mut constructions, true, |_, _, _| {});
        }

        let mut r = Racer::new(&inst, Method::Ama, SEED, u64::MAX, IG);
        let mut total = 0;
        // A construction is not cut short, so a slice with credit builds one
        // member and leaves a debt; the slices that follow spend nothing until
        // the debt is repaid.
        let mut productive = 0;
        while r.common.status_key == status::BREEDING {
            let spent = r.advance(&inst, 1);
            if spent > 0 {
                productive += 1;
            }
            total += spent;
        }
        assert_eq!(productive, POP as u64, "one member per slice that had credit");
        assert_eq!(total, constructions + POP as u64);
        assert_eq!(r.common.status_key, status::GENERATION);
        assert_eq!(r.common.phase_arg, POP as u32);
    }

    /// A generation costs the child, the repair pass and the scoring, plus a
    /// second repair when the mutation fires; and one unit of credit buys
    /// exactly one generation.
    #[test]
    fn one_credit_buys_exactly_one_generation() {
        let inst = fixture();
        let mut r = Racer::new(&inst, Method::Ama, 11, u64::MAX, IG);
        while r.common.status_key == status::BREEDING {
            r.advance(&inst, 1);
        }
        assert_eq!(r.common.status_arg, 0, "no generation has run yet");

        // The last construction left a debt; advance until it is repaid and a
        // generation runs.
        let mut spent = 0;
        while r.common.status_arg == 0 {
            spent = r.advance(&inst, 1);
        }
        assert_eq!(r.common.status_arg, 1, "exactly one generation");
        // A repair pass over 9 jobs charges at most 1+2+...+9 = 45, two of
        // them 90, and the child and its scoring are always charged.
        assert!((2..=92).contains(&spent), "generation charged {spent}");
    }

    #[test]
    fn the_incumbent_is_the_cheapest_member_and_is_consistent() {
        let inst = fixture();
        let r = run(&inst, 5, 15_000, 333);
        let incumbent = r.incumbent();
        assert_eq!(incumbent.total(), r.common.cur_cost);
        assert_eq!(crate::testing::brute(&inst, &incumbent.order), Some(incumbent.total()));
        assert!(r.common.best_cost <= incumbent.total());
    }

    /// A crossover child is an arbitrary order, so it can be infeasible as
    /// made. The jobs that would miss their deadline are rejected.
    #[test]
    fn a_crossover_child_keeps_only_the_jobs_that_meet_their_deadlines() {
        // Every job takes 5; jobs 0 and 2 must finish by 5, job 1 by 10.
        let inst = instance(
            "deadlines",
            1,
            0,
            &[],
            0,
            &[(0, 5, 0, 5, 0, 50, 5), (0, 5, 0, 10, 0, 50, 10), (0, 5, 0, 5, 0, 50, 5)],
        );
        let mut a = State::all_rejected(&inst);
        a.set_order(&inst, &[0, 1]);
        let mut b = State::all_rejected(&inst);
        b.set_order(&inst, &[2, 1]);

        let mut r = Racer::new(&inst, Method::Ama, 1, 1_000, IG);
        let Racer { common, body } = &mut r;
        let Body::Ama(ama) = body else { unreachable!() };
        ama.population = vec![a, b];
        let mut ctx = Ctx::open(&inst, common, 1_000);
        // Parents of two jobs always cut after the first: [0], then B's
        // other jobs [2, 1]. Job 2 would finish at 10, past its deadline.
        ama.crossover(&mut ctx, 0, 1);
        assert_eq!(ama.child.order, [0, 1]);
        assert_eq!(crate::testing::brute(&inst, &ama.child.order), Some(ama.child.total()));
    }

    #[test]
    fn the_mutation_threshold_is_thirty_five_percent() {
        assert_eq!(MUTATE_THRESHOLD, ((35u128 << 64) / 100) as u64);
    }
}
