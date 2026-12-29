#include "control.h"

static ControlState g_state;

int main(void)
{
    control_init(&g_state);
    for (;;) {
        control_step(&g_state, 0.0f);
    }
}
