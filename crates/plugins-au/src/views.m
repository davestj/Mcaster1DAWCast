// SPDX-License-Identifier: GPL-3.0-or-later
// Hosts ask for the window of an Audio Unit by the name of a class that lies in its bundle. The view itself is made in Rust.
// The name holds the version: an older one may be loaded in the same program.
#import <AudioUnit/AUCocoaUIView.h>
#import <Cocoa/Cocoa.h>

extern NSView *mc1_view(AudioUnit unit);

@interface MC1_VIEWS : NSObject <AUCocoaUIBase>
@end

@implementation MC1_VIEWS
- (unsigned)interfaceVersion {
    return 0;
}
- (NSView *)uiViewForAudioUnit:(AudioUnit)unit withSize:(NSSize)size {
    return mc1_view(unit);
}
@end

// Called, so that the linker keeps the class.
void mc1_keep_views(void) {
    [MC1_VIEWS class];
}
