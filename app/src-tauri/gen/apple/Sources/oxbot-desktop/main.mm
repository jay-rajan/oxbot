#include "bindings/bindings.h"

// Push notifications (Push.swift): set up before the app starts, so a tap
// that opens the app is heard.
extern "C" void oxbot_push_start(void);

int main(int argc, char * argv[]) {
	oxbot_push_start();
	ffi::start_app();
	return 0;
}
