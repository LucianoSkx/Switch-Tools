import 'package:flutter_test/flutter_test.dart';
import 'package:switch_tools/main.dart';

void main() {
  testWidgets('app shell renders', (tester) async {
    await tester.pumpWidget(const SwitchToolsApp());
    expect(find.text('Switch Tools'), findsWidgets);
  });
}
