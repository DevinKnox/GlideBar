#include "../glidebar.wh.cpp"
#include <cassert>
#include <cstdio>

using namespace glide;

void CheckMotion(const Motion& motion) {
    const double duration = motion.Duration();
    assert(std::isfinite(duration) && duration >= 0);
    for (int step = 0; step <= 200; ++step) {
        const auto s = motion.At(duration * step / 200);
        assert(s.position >= -1e-10 && s.position <= 1 + 1e-10);
        assert(std::isfinite(s.velocity));
    }
    if (motion.brakeMs > 0) {
        const auto mid = motion.At(motion.brakeMs);
        assert(std::abs(mid.velocity) < 1e-9);
        assert(std::abs(mid.position - motion.turn) < 1e-9);
    }
    const auto end = motion.At(duration);
    assert(end.velocity == 0 && end.position == motion.target);
}

int main() {
    assert(PointerZone(0, 2152, 0, 3840, 2160, 84, 8) == Zone::Edge);
    assert(PointerZone(3839, 2159, 0, 3840, 2160, 84, 8) == Zone::Edge);
    assert(PointerZone(3839, 2151, 0, 3840, 2160, 84, 8) == Zone::Bar);
    assert(PointerZone(105, 2076, 0, 3840, 2160, 84, 8) == Zone::Bar);
    assert(PointerZone(105, 2075, 0, 3840, 2160, 84, 8) == Zone::Outside);
    assert(PointerZone(3840, 2159, 0, 3840, 2160, 84, 8) == Zone::Outside);
    assert(PointerZone(-1, 2159, 0, 3840, 2160, 84, 8) == Zone::Outside);
    assert(PointerZone(100, 2160, 0, 3840, 2160, 84, 8) == Zone::Outside);
    for (double duration : {60., 145., 165., 500.}) {
        for (double start : {0., 1.}) {
            auto full = Motion::To({start, 0}, 1-start, duration);
            assert(full.Duration() == duration);
            CheckMotion(full);
            for (int i = 0; i <= 100; ++i) {
                const auto interrupted = full.At(i * duration / 100.);
                auto reverse = Motion::To(interrupted, start, duration);
                CheckMotion(reverse);
                assert(reverse.At(0).position == interrupted.position);
                assert(reverse.At(0).velocity == interrupted.velocity);
                for (double fraction : {.1, .5, .9, 1.}) {
                    const auto again = reverse.At(reverse.brakeMs * fraction);
                    auto resume = Motion::To(again, 1-start, duration);
                    CheckMotion(resume);
                    assert(resume.At(0).position == again.position);
                    assert(resume.At(0).velocity == again.velocity);
                }
            }
        }
    }
    std::puts("GlideBar: 8 boundary checks, 808 reversals, 3232 second reversals passed");
}
