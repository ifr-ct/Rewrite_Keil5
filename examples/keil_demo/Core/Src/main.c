#include "demo_ctrl.h"
#include "cmsis_stub.h"

volatile uint32_t g_demo_tick = 0U;
volatile float g_kp_shadow = 0.20f;
volatile float g_kp_used = 0.20f;

static DemoControllerState g_ctrl;

void DemoCtrl_Init(DemoControllerState *state)
{
    state->kp_shadow = g_kp_shadow;
    state->kp_used = g_kp_used;
    state->ki_shadow = 0.05f;
    state->output = 0.0f;
    state->tick = 0U;
}

void DemoCtrl_Step(DemoControllerState *state, float feedback, float setpoint)
{
    float err = setpoint - feedback;
    state->kp_used = state->kp_shadow;
    state->output = state->kp_used * err;
    state->tick++;
    g_demo_tick = state->tick;
}

int main(void)
{
    DemoCtrl_Init(&g_ctrl);
    for (;;) {
        DemoCtrl_Step(&g_ctrl, 0.0f, 1.0f);
        __NOP();
    }
}
